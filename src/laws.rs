//! Constructors without a body, defined by the equations of
//! their file. A free type name in an equation stands for any value. The
//! equations are read as statements about sequences and handed to the
//! solver, which returns ordinary Canon.
use crate::ast::{
    Block, Expr, FormatLitPart, FunctionDef, GenericParam, HtmlLitPart, Ident, Item, JsonLitPart,
    Module, Param, TypeExpr,
};
use crate::emit::{emit_expr, emit_item, emit_type_expr};
use crate::lexer::{Scanner, TokenKind};
use crate::parser::Parser;
use crate::syntax::written;
use crate::synthesis;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Name(String),
    Field(Box<Term>, String),
    Call(String, Vec<Term>),
    Number(i64),
    Literal(String),
    Lambda(Vec<String>, Box<Term>),
    Case(Box<Term>, Vec<(String, Term)>),
    // What no solver takes apart, as written.
    Text(String),
}
use Term::*;

impl Term {
    fn new(e: &Expr) -> Result<Self, String> {
        let all = |args: &[Expr]| {
            let flat = args.iter().flat_map(|a| match a {
                Expr::ProductValue { fields, .. } => fields.iter().collect::<Vec<_>>(),
                a => vec![a],
            });
            flat.map(Term::new).collect::<Result<Vec<_>, _>>()
        };
        Ok(match e {
            Expr::Ident(name) => Name(name.name.clone()),
            Expr::IntLit { value, .. } => Number(*value),
            Expr::FloatLit { .. } | Expr::StringLit { .. } => Literal(crate::emit::emit_expr(e)),
            Expr::Constructor { name, args, .. } => Call(name.name.clone(), all(args)?),
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let mut inputs = vec![Term::new(receiver)?];
                inputs.extend(all(args)?);
                Call(method.name.clone(), inputs)
            }
            Expr::FieldAccess {
                receiver, field, ..
            } => Field(Box::new(Term::new(receiver)?), field.name.clone()),
            Expr::Lambda { params, body, .. } if body.exprs.len() == 1 => {
                let names = params.iter().map(|p| stem(&emit_type_expr(&p.ty)).into());
                Lambda(names.collect(), Box::new(only(&body.exprs)?))
            }
            Expr::Match {
                scrutinee, arms, ..
            } if arms
                .iter()
                .all(|a| a.literals.is_empty() && a.body.exprs.len() == 1) =>
            {
                let arm = |a: &crate::ast::MatchArm| {
                    let tag = stem(&emit_type_expr(&a.param_ty)).to_string();
                    Ok((tag, only(&a.body.exprs)?))
                };
                let arms = arms.iter().map(arm).collect::<Result<_, String>>()?;
                Case(Box::new(Term::new(scrutinee)?), arms)
            }
            e => Text(crate::emit::emit_expr(e)),
        })
    }

    // Whether it holds a free name.
    fn open(&self) -> bool {
        match self {
            Name(_) => true,
            Field(t, _) => t.open(),
            Call(_, args) => args.iter().any(Term::open),
            Number(_) | Literal(_) => false,
            Lambda(..) => false,
            Case(t, _) => t.open(),
            Text(_) => true,
        }
    }

    fn mentions(&self, name: &str) -> bool {
        match self {
            Name(n) => n == name,
            Field(t, _) => t.mentions(name),
            Call(n, args) => n == name || args.iter().any(|a| a.mentions(name)),
            Number(_) | Literal(_) => false,
            Lambda(_, t) => t.mentions(name),
            Text(t) => t.contains(name),
            Case(t, arms) => t.mentions(name) || arms.iter().any(|(_, a)| a.mentions(name)),
        }
    }
}

impl std::fmt::Display for Term {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |all: &[Term]| {
            all.iter()
                .map(Term::to_string)
                .collect::<Vec<_>>()
                .join(" * ")
        };
        match self {
            Name(n) => write!(f, "{n}"),
            Field(t, n) => write!(f, "{t}.{n}"),
            Number(n) => write!(f, "{n}"),
            Literal(text) | Text(text) => write!(f, "{text}"),
            Call(n, args) => match &args[..] {
                [] => write!(f, "{n}()"),
                [one] => write!(f, "{one} -> {n}"),
                [first, rest @ ..] => write!(f, "{first} -> {n}({})", list(rest)),
            },
            Lambda(names, body) => write!(f, "({}) => … {{ {body} }}", names.join(" * ")),
            Case(on, _) => write!(f, "{on} -> ( … )"),
        }
    }
}

fn only(exprs: &[Expr]) -> Result<Term, String> {
    match exprs {
        [one] => Term::new(one),
        _ => Err("expected one expression".into()),
    }
}

fn stem(ty: &str) -> &str {
    ty.split('<').next().unwrap()
}

/// A factor of a sequence: any entries, or one entry by its parts.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Many(String),
    One(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    List(Vec<Piece>),
    Flag(bool),
    Maybe(Option<String>),
    Length(Vec<Piece>),
}

struct Operation {
    head: String,
    inputs: Vec<String>,
    // The name it is called by, and what it returns.
    name: String,
    output: String,
    ordered: Vec<String>,
}

struct Laws {
    types: BTreeMap<String, String>,
    generics: Vec<String>,
    ops: Vec<Operation>,
    laws: Vec<(Term, Term)>,
    raw: Vec<(Expr, Expr)>,
    // What other files say of the numbers of their types.
    bounds: BTreeMap<String, Vec<Bound>>,
    texts: BTreeMap<String, Vec<Vec<Shape>>>,
    // The words of the file, and those that a type found would take.
    named: BTreeSet<String>,
    taken: RefCell<BTreeSet<String>>,
    // What a search for a value needs of the lists of digits.
    asked: RefCell<Vec<String>>,
}

// The type that a block declares.
fn declared(block: &str) -> Option<&str> {
    let (name, _) = block.split_once(" = ")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "<>,: ".contains(c);
    let ty = name.starts_with(|c: char| c.is_ascii_uppercase()) && name.chars().all(plain);
    ty.then_some(stem(name))
}

// The type that a block declares or constructs.
fn made(block: &str) -> &str {
    let built = || {
        let made = block.split(" {").next()?.rsplit_once("=> ")?.1;
        let held = ["Option<", "Result<"].iter();
        Some(held.fold(made, |ty, wrap| ty.strip_prefix(wrap).unwrap_or(ty)))
    };
    let ty = declared(block).or_else(built).unwrap_or(block);
    ty.split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap()
}

// The blocks found, without the types that none of the others needs.
fn needed(mut blocks: Vec<&str>) -> Vec<&str> {
    let mut unasked: BTreeSet<&str> = blocks.iter().filter_map(|b| declared(b)).collect();
    loop {
        let asked = blocks.iter().filter(|b| !unasked.contains(made(b)));
        let words = asked.flat_map(|b| b.split(|c: char| !c.is_ascii_alphanumeric()));
        let words: BTreeSet<_> = words.filter(|word| unasked.contains(word)).collect();
        if words.is_empty() {
            blocks.retain(|b| !unasked.contains(made(b)));
            return blocks;
        }
        unasked.retain(|ty| !words.contains(ty));
    }
}

/// The types of a file that were found from its laws.
pub fn names_found(source: &str, found: &str) -> Vec<String> {
    let declared = |text: &str| {
        let tokens = Scanner::new(text).scan_tokens().ok();
        let module = tokens.and_then(|t| Parser::new(t).parse().ok());
        let items = module.map_or(vec![], |m| m.items);
        let names = items.into_iter().filter_map(|item| match item {
            Item::TypeDef(def) => Some(def.name.name),
            Item::Function(_) => None,
        });
        names.collect::<BTreeSet<_>>()
    };
    let given = declared(source);
    declared(found).difference(&given).cloned().collect()
}

// `Digit -> Ge(48) = True()`.
type Bound = (String, i64, bool);

/// A type of another file, the laws that bound its numbers and the shapes
/// of its texts.
#[derive(Clone)]
pub struct Known {
    body: String,
    bounds: Vec<Bound>,
    shapes: Vec<Vec<Shape>>,
    // What its shapes hold of its own file, under a name that starts with
    // its own: this file may have another type of that name.
    holds: Vec<(String, Known)>,
}

fn bound(l: &Term, r: &Term, name: &str) -> Option<Bound> {
    match (l, r) {
        (Call(test, args), Call(said, none)) if none.is_empty() => match &args[..] {
            [Name(n), Number(number)] if n == name => Some((test.clone(), *number, said == "True")),
            _ => None,
        },
        _ => None,
    }
}

/// The laws of a file beside the declarations found for it: each becomes
/// a declaration over the types it names, which the checker reads like
/// any other. A generic law is read twice, at different types, so that
/// it leans on no type in particular.
pub fn state(module: &mut Module, source: &str, file: u32) -> crate::error::Result<()> {
    let written = Parser::new(Scanner::in_file(source, file).scan_tokens()?).parse()?;
    let mut ordered = BTreeMap::new();
    // The types a bound is known to hold for, when the file says which.
    let mut held = BTreeMap::new();
    let mut inputs = Vec::new();
    let mut fields = Vec::new();
    for item in &written.items {
        let params = match item {
            Item::Function(f) => {
                let is_one = f.generic_params.is_empty();
                for p in &f.params {
                    match &p.ty {
                        TypeExpr::Product { fields, .. } => {
                            inputs.extend(fields.iter().map(|ty| (is_one, ty.clone())))
                        }
                        ty => inputs.push((is_one, ty.clone())),
                    }
                }
                &f.generic_params
            }
            Item::TypeDef(def) => {
                if let TypeExpr::Product { fields: all, .. } = &def.body {
                    let names = all.iter().map(emit_type_expr);
                    fields.extend(names.map(|f| (def.name.name.clone(), stem(&f).to_string())));
                }
                &def.generic_params
            }
        };
        for p in params {
            *ordered.entry(p.name.name.clone()).or_insert(false) |= p.bound.is_some();
            let Some(bound) = p.bound.as_ref().map(emit_type_expr) else {
                continue;
            };
            let types = written.items.iter().filter_map(|item| match item {
                Item::Function(f) if f.name.name == bound && f.generic_params.is_empty() => {
                    f.params.first().map(|p| match &p.ty {
                        TypeExpr::Repeat { ty, .. } => emit_type_expr(ty),
                        ty => emit_type_expr(ty),
                    })
                }
                _ => None,
            });
            let types = types.collect::<Vec<_>>();
            if !types.is_empty() {
                held.insert(p.name.name.clone(), types);
            }
        }
    }
    let named = |name: &str, span| TypeExpr::Named {
        name: name.to_string(),
        generics: vec![],
        span,
    };
    // A text of the shape a law gives is a value of the type it reads.
    let texts = written.items.iter().filter_map(|item| match item {
        Item::Function(f) if f.sides().is_none() => Some(Operation::new(f)),
        _ => None,
    });
    let texts = texts.filter(|op| op.arity() == 1).collect::<Vec<_>>();
    let read = |law: &Expr| {
        let mut reads = texts.iter().filter(|op| shape(law, &op.name).is_some());
        let op = reads.next()?;
        let other = op.inputs[0] != "String" && reads.next().is_none();
        other.then(|| (emit(shape(law, &op.name).unwrap()), op.inputs[0].clone()))
    };
    let mut laws = Vec::new();
    for item in &written.items {
        let Item::Function(law) = item else { continue };
        let Some((left, right)) = law.sides() else {
            continue;
        };
        // What a `?` lets out is given by the constructor the law defines.
        let given = match left {
            Expr::MethodCall { method, .. } => &method.name,
            Expr::Constructor { name, .. } => &name.name,
            _ => "",
        };
        let mut given = written.items.iter().filter_map(|item| match item {
            Item::Function(f) => (Operation::new(f).name == given).then_some(&f.return_ty),
            _ => None,
        });
        let return_ty = given.next().filter(|_| emit(right).contains('?'));
        let return_ty = return_ty.unwrap_or(&law.return_ty).clone();
        let mut sides = vec![left.clone(), right.clone()];
        let mut free = BTreeMap::new();
        for side in &mut sides {
            variables(side, &fields, &mut vec![], &mut free);
        }
        if let Some((text, input)) = read(left) {
            put(&mut sides[0], &text, &input);
            free.entry(input).or_insert((true, 0));
        }
        // Without a variable, it may be a test: those stay.
        let text = emit_item(item);
        if free.is_empty() && module.items.iter().any(|i| emit_item(i) == text) {
            continue;
        }
        let params = free.iter().map(|(name, (whole, repeated))| {
            // Any `Agenda<S, T>`, before an `Agenda<Int, Int>`.
            let input = { inputs.iter() }.filter(|(_, ty)| stem(&emit_type_expr(ty)) == name);
            let input = input.min_by_key(|(is_one, _)| *is_one);
            let ty = Box::new(input.map_or(named(name, law.span), |(_, ty)| ty.clone()));
            let (count, span) = (*repeated, law.span);
            // `Attribute` beside `Attribute.1` is one value and its part.
            let ty = match count {
                _ if *whole => *ty,
                0 => *ty,
                _ => TypeExpr::Repeat { ty, count, span },
            };
            Param { ty, span }
        });
        let params = params.collect::<Vec<_>>();
        for (turn, types) in [["Int", "String", "Bool"], ["String", "Int", "Float"]]
            .iter()
            .enumerate()
        {
            let mut by_order = ordered.iter().collect::<Vec<_>>();
            by_order.sort_by_key(|(_, ordered)| !**ordered);
            let generic_params = by_order.iter().zip(types.iter().cycle());
            let generic_params = generic_params.map(|((name, _), at)| GenericParam {
                name: Ident {
                    name: name.to_string(),
                    span: law.span,
                },
                bound: Some(named(
                    held.get(&name[..])
                        .map_or(at, |types| &types[turn % types.len()]),
                    law.span,
                )),
                span: law.span,
            });
            laws.push(Item::Function(FunctionDef {
                generic_params: generic_params.collect(),
                params: params.clone(),
                return_ty: return_ty.clone(),
                body: Block {
                    exprs: sides.clone(),
                    span: law.span,
                },
                ..law.clone()
            }));
            if ordered.is_empty() {
                break;
            }
        }
    }
    let texts = laws.iter().filter_map(|item| match item {
        Item::Function(f) => Some((f.span.start, f.span.end)),
        _ => None,
    });
    let texts = texts.collect::<Vec<_>>();
    // Refused laws leave the file as written: its equations are here.
    module.items.retain(|item| match item {
        Item::Function(f) if f.sides().is_some() => !texts.contains(&(f.span.start, f.span.end)),
        _ => true,
    });
    module.items.extend(laws);
    Ok(())
}

// The names an expression leaves free, and how many of each it speaks
// of (`List.1`, `List.2`). `Node -> Height` over a field reads it.
fn variables(
    e: &mut Expr,
    fields: &[(String, String)],
    bound: &mut Vec<String>,
    free: &mut BTreeMap<String, (bool, u64)>,
) {
    if let Expr::MethodCall {
        receiver,
        method,
        args,
        span,
        ..
    } = e
    {
        if let (Expr::Ident(of), true) = (&**receiver, args.is_empty()) {
            if fields.contains(&(of.name.clone(), method.name.clone())) {
                *e = Expr::FieldAccess {
                    receiver: receiver.clone(),
                    field: method.clone(),
                    span: *span,
                };
            }
        }
    }
    let names = |ty: &TypeExpr| {
        let mut all = vec![];
        match ty {
            TypeExpr::Product { fields, .. } => all.extend(fields.iter().map(emit_type_expr)),
            ty => all.push(emit_type_expr(ty)),
        }
        // An arm binds what its variant holds.
        let held = all[0].split_once('<').map(|(_, h)| h.trim_end_matches('>'));
        all.extend(held.map(str::to_string));
        all.iter().map(|n| stem(n).to_string()).collect::<Vec<_>>()
    };
    match e {
        Expr::Ident(id) if id.name != "Unit" && !bound.contains(&id.name) => {
            free.entry(id.name.clone()).or_default().0 = true;
        }
        Expr::FieldAccess {
            receiver, field, ..
        } => match (&**receiver, field.name.parse::<u64>()) {
            (Expr::Ident(id), Ok(n)) if !bound.contains(&id.name) => {
                let (_, count) = free.entry(id.name.clone()).or_default();
                *count = n.max(*count);
            }
            _ => variables(receiver, fields, bound, free),
        },
        Expr::Constructor { args, .. } | Expr::ProductValue { fields: args, .. } => args
            .iter_mut()
            .for_each(|a| variables(a, fields, bound, free)),
        Expr::MethodCall { receiver, args, .. } => {
            variables(receiver, fields, bound, free);
            args.iter_mut()
                .for_each(|a| variables(a, fields, bound, free));
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => {
            variables(inner, fields, bound, free)
        }
        Expr::Lambda { params, body, .. } => {
            let outer = bound.len();
            params.iter().for_each(|p| bound.extend(names(&p.ty)));
            body.exprs
                .iter_mut()
                .for_each(|x| variables(x, fields, bound, free));
            bound.truncate(outer);
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            variables(scrutinee, fields, bound, free);
            for arm in arms {
                let outer = bound.len();
                if arm.literals.is_empty() {
                    bound.extend(names(&arm.param_ty));
                }
                arm.body
                    .exprs
                    .iter_mut()
                    .for_each(|x| variables(x, fields, bound, free));
                bound.truncate(outer);
            }
        }
        e => holes(e)
            .into_iter()
            .for_each(|x| variables(x, fields, bound, free)),
    }
}

// The expressions a literal is filled with.
fn holes(e: &mut Expr) -> Vec<&mut Expr> {
    match e {
        Expr::FormatLit { parts, .. } => (parts.iter_mut())
            .filter_map(|p| match p {
                FormatLitPart::Interp(e) => Some(&mut **e),
                _ => None,
            })
            .collect(),
        Expr::JsonLit { parts, .. } => (parts.iter_mut())
            .filter_map(|p| match p {
                JsonLitPart::Interp(e) => Some(&mut **e),
                _ => None,
            })
            .collect(),
        Expr::HtmlLit { parts, .. } => (parts.iter_mut())
            .filter_map(|p| match p {
                HtmlLitPart::Interp(e) => Some(&mut **e),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// The same for a file being loaded: a refusal points at the arrow or the
/// law it names.
pub fn expand_in(
    source: &str,
    file: u32,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> crate::error::Result<Option<String>> {
    expand(source, outside).map_err(|refusal| {
        let mut parser = Parser::new(
            Scanner::in_file(source, file)
                .scan_tokens()
                .unwrap_or_default(),
        );
        let (module, _) = parser.parse_recover();
        let (message, span) = reported(refusal, &module.items);
        crate::error::CanonError::CheckError { message, span }
    })
}

/// Why no body follows from a law, and where: the law that `refusal`
/// quotes, or the constructor it is about.
fn reported(refusal: String, items: &[Item]) -> (String, crate::error::Span) {
    let mut message = refusal;
    let mut span = crate::error::Span::default();
    for item in items {
        let Item::Function(f) = item else { continue };
        let quoted = match f.sides() {
            None => format!("{}: ", Operation::new(f).head),
            Some((left, right)) => match (Term::new(left), Term::new(right)) {
                (Ok(left), Ok(right)) => format!("{left} = {right}"),
                _ => continue,
            },
        };
        if message.contains(&quoted) {
            let this = if f.sides().is_some() { "this law" } else { "" };
            message = message.replace(&quoted, this).replace("this law: ", "");
            // The law says more than the constructor does.
            if span.line == 0 || f.sides().is_some() {
                span = f.span;
            }
        }
    }
    // The names it speaks of are the core's: they are read as quoted.
    let mut quoted = false;
    let mut words = message.split(' ').map(|word| {
        let at_start = !quoted;
        quoted ^= word.matches(['`', '"']).count() % 2 == 1;
        let name = word.trim_end_matches([',', ':', ';', '.', ')']);
        match at_start && name.starts_with(|c: char| c.is_ascii_uppercase()) {
            true => format!("`{name}`{}", &word[name.len()..]),
            false => word.to_string(),
        }
    });
    (words.by_ref().collect::<Vec<_>>().join(" "), span)
}

/// The module with every body found, or none if it has no law to solve.
/// `outside` is the body of a type declared elsewhere.
pub fn expand(
    source: &str,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> Result<Option<String>, String> {
    // The loader reports a source that does not parse.
    let tokens = Scanner::new(source).scan_tokens();
    let Some(mut module) = tokens.ok().and_then(|t| Parser::new(t).parse().ok()) else {
        return Ok(None);
    };
    let named: BTreeSet<String> = source
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_string)
        .collect();
    let taken = loop {
        match bodies(&module, source, &named, outside) {
            Ok(Ok(found)) => return Ok(found),
            Ok(Err(taken)) => break taken,
            Err(refusal) if !computed(&mut module, source, &refusal) => return Err(refusal),
            Err(_) => {}
        }
    };
    // A type found would have the name of one that the file speaks of: that
    // one steps aside while the bodies are found, then the other does.
    let fresh = |name: &str, end: &str| {
        let mut other = format!("{name}{end}");
        while named.contains(&other) {
            other += end;
        }
        other
    };
    let aside = |name: &String| (name.clone(), fresh(name, "Given"));
    let aside: HashMap<_, _> = taken.iter().map(aside).collect();
    let given: HashMap<_, _> = aside.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
    for item in &mut module.items {
        crate::ast::rename_item(item, &aside);
    }
    let named = named.iter().map(|n| aside.get(n).unwrap_or(n).clone());
    let known = |name: &str| outside(given.get(name).map_or(name, |n| n));
    let back = |error: String| {
        let whole = |text: String, (a, b): (&String, &String)| text.replace(a, b);
        given.iter().fold(error, whole)
    };
    let found = bodies(&module, source, &named.collect(), &known).map_err(back)?;
    let Ok(Some(found)) = found else {
        let taken = taken.into_iter().collect::<Vec<_>>().join(", ");
        return Err(format!("the bodies found need the name {taken}"));
    };
    let tokens = Scanner::new(&found).scan_tokens();
    let mut module = tokens
        .and_then(|t| Parser::new(t).parse())
        .map_err(|e| e.to_string())?;
    let found = taken.iter().map(|n| (n.clone(), fresh(n, "Found")));
    let names: HashMap<_, _> = given.into_iter().chain(found).collect();
    let imports = module.imports.iter().map(|i| {
        let name = &i.name.name;
        format!("{} <- {}", names.get(name).unwrap_or(name), i.path)
    });
    let mut out = imports.collect::<Vec<_>>();
    for item in &mut module.items {
        crate::ast::rename_item(item, &names);
        out.push(emit_item(item).trim().into());
    }
    let text = canonical(&out)?;
    Ok(Some(text))
}

/// Whether one law alone speaks of the constructor that `refusal` is about,
/// and says what it gives for any input: that is its body then.
fn computed(module: &mut Module, source: &str, refusal: &str) -> bool {
    let ops = module
        .items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match item {
            Item::Function(f) if is_bare(f, source) => Some((at, Operation::new(f))),
            _ => None,
        });
    let found = { ops }.find_map(|(at, op)| {
        let mine = module.items.iter().enumerate().filter_map(|(law, item)| {
            let Item::Function(f) = item else { return None };
            let (left, right) = f.sides()?;
            let of = |e| Term::new(e).is_ok_and(|t| t.mentions(&op.name));
            (of(left) || of(right)).then(|| (law, emit_expr(left), left, right))
        });
        let mine: Vec<_> = mine.collect();
        let [(law, left, inputs, right)] = &mine[..] else {
            return None;
        };
        let inputs = called(inputs, &op)?;
        let is_any =
            { inputs.iter().map(emit_expr) }.eq(op.inputs.iter().map(|i| stem(i).to_string()));
        let is_refused =
            refusal.starts_with(&format!("{left} = ")) || refusal.starts_with(&op.head);
        let is_itself = emit_expr(right).contains(left);
        (is_any && is_refused && !is_itself).then(|| (at, *law, (*right).clone()))
    });
    let Some((at, law, body)) = found else {
        return false;
    };
    if let Item::Function(f) = &mut module.items[at] {
        f.body.exprs = vec![body];
    }
    module.items.remove(law);
    true
}

/// `items` in canonical form. The tree they come from names a builtin
/// as it does a type (`Length`), which the formatter would write as a
/// construction.
pub fn canonical(items: &[String]) -> Result<String, String> {
    let mut text = items.join("\n\n");
    let tokens = Scanner::new(&text).scan_tokens();
    for pair in tokens.map_err(|e| e.to_string())?.windows(2) {
        let name = &pair[1].lexeme;
        if pair[0].kind == TokenKind::Arrow && crate::ast::is_builtin_pipe_vocabulary(name) {
            let start = pair[1].span.start;
            text.replace_range(start..start + name.len(), &crate::ast::lowercased(name));
        }
    }
    crate::emit::rewritten(&text).map_err(|e| e.to_string())
}

// The file with the bodies its laws ask for, or the names that they take
// from it.
/// Whether a constructor has no body: its laws define it.
pub fn is_bare(f: &FunctionDef, source: &str) -> bool {
    let braces = source
        .get(f.body.span.start..)
        .is_some_and(|s| s.starts_with('{'));
    f.body.exprs.is_empty() && !braces && f.extern_wasm.is_none()
}

fn bodies(
    module: &Module,
    source: &str,
    named: &BTreeSet<String>,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> Result<Result<Option<String>, BTreeSet<String>>, String> {
    let bare = |f: &FunctionDef| is_bare(f, source);
    if !module
        .items
        .iter()
        .any(|item| matches!(item, Item::Function(f) if bare(f)))
    {
        return Ok(Ok(None));
    }
    let mut all = Laws {
        types: BTreeMap::new(),
        generics: vec![],
        ops: vec![],
        laws: vec![],
        raw: vec![],
        bounds: BTreeMap::new(),
        texts: BTreeMap::new(),
        named: named.clone(),
        taken: RefCell::default(),
        asked: RefCell::default(),
    };
    let mut equations = Vec::new();
    let mut out: Vec<_> = (module.imports.iter())
        .map(|i| format!("{} <- {}", i.name.name, i.path))
        .collect();
    for item in &module.items {
        match item {
            Item::TypeDef(def) => {
                let name = format!("{}{}", def.name.name, generics(&def.generic_params));
                all.types.insert(name, emit_type_expr(&def.body));
                out.push(emit_item(item).trim().into());
            }
            Item::Function(f) if f.name.name == "=" => {
                let Some(Expr::MethodCall { receiver, args, .. }) = f.body.exprs.first() else {
                    continue;
                };
                all.laws.push((Term::new(receiver)?, Term::new(&args[0])?));
                all.raw.push(((**receiver).clone(), args[0].clone()));
                equations.push(emit_item(item));
            }
            Item::Function(f) if bare(f) => {
                all.ops.push(Operation::new(f));
                all.generics
                    .extend(f.generic_params.iter().map(|p| p.name.name.clone()));
            }
            Item::Function(_) => out.push(emit_item(item).trim().into()),
        }
    }
    // A constructor may join the family of a type of the prelude.
    let mut named: Vec<String> = (all.ops.iter())
        .flat_map(|op| op.inputs.iter().chain([&op.output]))
        .chain(all.types.values())
        .flat_map(|ty| ty.split(|c: char| !c.is_alphanumeric()))
        .map(str::to_string)
        .collect();
    // And so may what a hole stands for.
    for (l, _) in &all.raw {
        let text = match l {
            Expr::MethodCall { receiver, .. } => receiver,
            Expr::Constructor { args, .. } if args.len() == 1 => &args[0],
            _ => continue,
        };
        if let Expr::FormatLit { .. } = text {
            named.extend(holes_of(&pieces(text, "").unwrap_or_default()));
        }
    }
    let mut elsewhere = Vec::new();
    while let Some(name) = named.pop() {
        if !all.types.keys().any(|t| stem(t) == stem(&name)) {
            if let Some(mut known) = outside(&name) {
                let mut holds = std::mem::take(&mut known.holds);
                if let Some((taken, _)) = holds.iter().find(|(n, _)| all.named.contains(n)) {
                    return Err(format!("{name}: its texts need the name {taken}"));
                }
                holds.push((name, known));
                for (name, known) in holds {
                    elsewhere.push(format!("{name} = {}", known.body));
                    named.push(known.body.clone());
                    named.extend(known.shapes.iter().flat_map(|shape| holes_of(shape)));
                    all.bounds.insert(name.clone(), known.bounds);
                    all.texts.insert(name.clone(), known.shapes);
                    all.types.insert(name, known.body);
                }
            }
        }
    }
    let solved = all.solve();
    let taken = all.taken.take();
    if !taken.is_empty() {
        return Ok(Err(taken));
    }
    let (found, tests) = solved?;
    out.extend(tests.into_iter().map(|i| equations[i].trim().to_string()));
    let mut blocks: Vec<&str> = Vec::new();
    for block in found.iter().flat_map(|text| text.trim().split("\n\n")) {
        let same = |b: &String| b.split_whitespace().eq(block.split_whitespace());
        let written = out.iter().chain(&elsewhere).any(same);
        if !written && !blocks.contains(&block) {
            blocks.push(block);
        }
    }
    let blocks = needed(blocks);
    out.extend(blocks.into_iter().map(str::to_string));
    if std::env::var_os("CANON_LAWS").is_some() {
        eprintln!("{}\n", out.join("\n\n"));
    }
    let text = canonical(&out)?;
    Ok(Ok(Some(text)))
}

fn generics(params: &[GenericParam]) -> String {
    let one = |p: &GenericParam| match &p.bound {
        Some(bound) => format!("{}: {}", p.name.name, emit_type_expr(bound)),
        None => p.name.name.clone(),
    };
    match params {
        [] => String::new(),
        all => format!("<{}>", all.iter().map(one).collect::<Vec<_>>().join(", ")),
    }
}

impl Operation {
    fn new(f: &FunctionDef) -> Self {
        let mut inputs = Vec::new();
        for p in &f.params {
            match &p.ty {
                TypeExpr::Product { fields, .. } => {
                    inputs.extend(fields.iter().map(emit_type_expr))
                }
                ty => inputs.push(emit_type_expr(ty)),
            }
        }
        inputs.retain(|i| i != "Unit");
        let output = emit_type_expr(&f.return_ty);
        let peeled = ["Option<", "Result<"]
            .iter()
            .find_map(|of| output.strip_prefix(of))
            .map_or(&output[..], |of| of.split([',', '>']).next().unwrap());
        // `Password * Session => Result<Session, Refused>` is a command too.
        let built = [&output[..], peeled].map(str::to_string);
        let same = |i: &String| built.contains(i);
        let message = inputs.iter().find(|i| inputs.iter().any(same) && !same(i));
        let name = stem(message.map_or(peeled, |m| m)).to_string();
        let shown = if inputs.is_empty() {
            "Unit".to_string()
        } else {
            inputs.join(" * ")
        };
        let ordered = f.generic_params.iter().filter(|p| p.bound.is_some());
        Operation {
            head: match generics(&f.generic_params) {
                g if g.is_empty() && shown.ends_with('>') => format!("({shown}) => {output}"),
                g if g.is_empty() => format!("{shown} => {output}"),
                g => format!("{g}({shown}) => {output}"),
            },
            inputs,
            name,
            output,
            ordered: ordered.map(|p| p.name.name.clone()).collect(),
        }
    }
}

impl Operation {
    // What the output wraps its type in, if it may be missing.
    fn wrapped(&self) -> Option<&'static str> {
        match &self.output {
            o if *o == format!("Option<{}>", self.name) => Some("Some"),
            o if o.starts_with(&format!("Result<{}, ", self.name)) => Some("Ok"),
            _ => None,
        }
    }

    // `T^2` is two inputs.
    fn arity(&self) -> usize {
        let count = |i: &String| i.split_once('^').map_or(1, |(_, n)| n.parse().unwrap_or(1));
        self.inputs.iter().map(count).sum()
    }
}

impl Laws {
    // The type an alias finally stands for.
    fn root(&self, ty: &str) -> String {
        let mut ty = ty.to_string();
        loop {
            let def = self.types.iter().find(|(n, _)| stem(n) == stem(&ty));
            match def {
                Some((_, body)) if !body.contains(" + ") && !body.contains(" * ") => {
                    ty = body.clone();
                }
                _ => return ty,
            }
        }
    }

    fn solve(&self) -> Result<(Vec<String>, Vec<usize>), String> {
        let mut out = Vec::new();
        let mut used = vec![false; self.laws.len()];
        let mut done = vec![false; self.ops.len()];
        for (i, op) in self.ops.iter().enumerate() {
            if let Some(found) = self.extreme(op, &mut used)? {
                out.push(found);
                done[i] = true;
            }
        }
        for op in &self.ops {
            if let Some(found) = self.valued(op, &mut used, &mut done)? {
                out.push(found);
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.powered(op, &mut used)? {
                    out.push(found);
                    done[i] = true;
                }
            }
        }
        let mut blocks: Vec<Blocks> = Vec::new();
        for (i, op) in self.ops.iter().enumerate() {
            if let Some(found) = self.blocks(op, &mut used)? {
                out.push(self.forwards(&found));
                blocks.push(found);
                done[i] = true;
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.unblocked(op, &blocks, &mut used)? {
                    out.push(found);
                    done[i] = true;
                }
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.reread(op, &mut used)? {
                    out.push(found);
                    done[i] = true;
                }
            }
        }
        out.extend(self.shaped(&mut used, &mut done)?);
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.written(op, &mut used)? {
                    out.push(found);
                    done[i] = true;
                }
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            let carrier = op.inputs.first().and_then(|c| {
                let sum = self.types.get(c)?;
                (sum.contains(" + ") && self.root(&op.output).starts_with("List<")).then_some(c)
            });
            let Some(carrier) = carrier.filter(|_| op.inputs.len() == 1) else {
                continue;
            };
            let variant = |t: &Term| match t {
                Call(name, args) if *name == op.name => match &args[..] {
                    [Name(v)] => Some(v.clone()),
                    [Call(v, args)] if args.is_empty() => Some(v.clone()),
                    _ => None,
                },
                _ => None,
            };
            let sum = &self.types[carrier];
            let defines = |v: &String| sum.split(" + ").any(|t| stem(t) == v);
            if self
                .laws
                .iter()
                .any(|(l, _)| variant(l).is_some_and(|v| defines(&v)))
            {
                let mut view = View {
                    laws: self,
                    view: op,
                    carrier,
                    entry: vec![],
                    sorted: false,
                    distinct: false,
                };
                out.push(view.solve(&mut used, &mut done)?);
            }
            let _ = i;
        }
        // Laws that spell a value belong to one constructor: they go first.
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.bounded(op, &mut used)? {
                    out.push(found);
                    done[i] = true;
                    continue;
                }
                if let Some(found) = self.defined(op, &mut used)? {
                    out.push(found);
                    done[i] = true;
                }
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                out.push(self.alone(op, &mut used)?);
            }
        }
        // An equation between values is an ordinary test.
        let rest = (0..used.len()).filter(|&i| !used[i]).collect::<Vec<_>>();
        for &i in &rest {
            let (l, r) = &self.laws[i];
            if l.open() || r.open() {
                return Err(format!("no passage follows from {l} = {r}"));
            }
        }
        Ok((out, rest))
    }

    // The inputs as a law names them, with the variants of each.
    fn subjects(&self, op: &Operation) -> Vec<Subject> {
        let mut subjects = Vec::new();
        for input in &op.inputs {
            let variants = self.variants(input);
            match input.split_once('^') {
                Some((ty, n)) => {
                    let variants = self.variants(ty);
                    let n = n.parse::<usize>().unwrap_or(1);
                    subjects.extend((1..=n).map(|i| (format!("{ty}.{i}"), variants.clone())));
                }
                None => subjects.push((stem(input).to_string(), variants)),
            }
        }
        // `Option<T>^2` is spoken of as `Option.1`.
        for (name, _) in &mut subjects {
            if let Some((ty, i)) = name.clone().rsplit_once('.') {
                *name = format!("{}.{i}", stem(ty));
            }
        }
        subjects
    }

    // What laws `inputs -> Op = value` spell, one for each way the inputs
    // can be. None if they say it by other means.
    fn defined(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let subjects = self.subjects(op);
        let mut rows = Vec::new();
        let mut told = Vec::new();
        for (at, (l, r)) in self.raw.iter().enumerate() {
            if used[at] {
                continue;
            }
            let Some(row) = row(l, r, &op.name, &subjects) else {
                continue;
            };
            let said = emit(l);
            let again = |value: &String| {
                value.match_indices(&said).any(|(at, _)| {
                    let next = value[at + said.len()..].chars().next();
                    !value[..at].trim_end().ends_with("->")
                        && !next.is_some_and(|c| c == '(' || c.is_ascii_alphanumeric())
                })
            };
            // A hole is converted by the same constructor.
            let itself = op.name == "String"
                && matches!(r, Expr::FormatLit { parts, .. } if parts.iter().any(|p| {
                    matches!(p, FormatLitPart::Interp(e) if said == format!("{} -> String", emit(e)))
                }));
            if itself || in_scope(r, &said).iter().any(again) {
                return Err(format!("{}: {said} = {} says nothing", op.head, emit(r)));
            }
            used[at] = true;
            rows.push(row);
            told.push((l, r));
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let one = |rows: &[Row]| {
            let body = dispatched(&subjects, rows);
            body.map_err(|e| format!("{}: {e}", op.head))
        };
        let body = one(&rows)?;
        let Some(values) = self.gathered(op, told.iter().map(|(_, r)| *r)) else {
            return Ok(Some(format!("{} {{ {body} }}", op.head)));
        };
        let rows = told.iter().zip(&values);
        let rows = rows.filter_map(|((l, _), r)| row(l, r, &op.name, &subjects));
        let body = one(&rows.collect::<Vec<_>>())?;
        let (name, inputs) = (&op.name, op.inputs.join(" * "));
        let of = op.output.strip_prefix(&name[..]).unwrap_or("");
        let list = self.root(&op.output);
        let generic = match op.head.split_once(">(") {
            Some((params, _)) if op.head.starts_with('<') => format!("{params}>"),
            _ => String::new(),
        };
        let handed: Vec<_> = subjects.iter().map(|(n, _)| &n[..]).collect();
        Ok(Some(format!(
            "{name}Before{of} = {list}\n\n{name}After{of} = {list}\n\n{} {{ List() -> {name}Before -> {name}After({}) -> {name} }}\n\n{generic}({inputs} * {name}Before{of}) => {name}After{of} {{ {body} }}",
            op.head,
            handed.join(" * ")
        )))
    }

    // A list told as its first entries, then what the rest gives:
    // `List(x) -> Joined(rest -> Op)`. `Joined` may be done in any order,
    // so what comes before is handed on and no call waits for another.
    fn gathered<'a>(
        &self,
        op: &Operation,
        values: impl Iterator<Item = &'a Expr>,
    ) -> Option<Vec<Expr>> {
        let list = |ty: &str| self.root(ty).starts_with("List<");
        if !list(&op.output) || (op.arity() == 1 && op.inputs.iter().any(|i| list(i))) {
            return None;
        }
        let mut values: Vec<Expr> = values.cloned().collect();
        let mut again = false;
        for value in &mut values {
            again |= handed_on(value, op)?;
        }
        again.then_some(values)
    }

    // The arms that tell the values of a type apart, by name.
    fn variants(&self, ty: &str) -> Vec<(String, String)> {
        let root = self.root(ty);
        let args = root.split_once('<').map(|(_, a)| &a[..a.len() - 1]);
        let arms: Vec<String> = match (stem(&root), args) {
            ("Bool", None) => vec!["False".into(), "True".into()],
            ("Option", Some(of)) => vec!["None".into(), format!("Some<{of}>")],
            ("Result", Some(of)) => {
                let mut depth = 0;
                let comma = of.find(|c| {
                    depth += i32::from(c == '<') - i32::from(c == '>');
                    c == ',' && depth == 0
                });
                let (ok, err) = of.split_at(comma.unwrap_or(of.len()));
                let err = err.trim_start_matches(", ");
                vec![format!("Err<{err}>"), format!("Ok<{ok}>")]
            }
            _ => {
                let def = self.types.iter().find(|(n, _)| stem(n) == stem(&root));
                let sum = def.map_or("", |(_, body)| body);
                let all = sum.split(" + ").filter(|_| sum.contains(" + "));
                all.map(str::to_string).collect()
            }
        };
        arms.into_iter()
            .map(|a| (stem(&a).to_string(), a))
            .collect()
    }

    // A list of digits read as a number: `List() -> Value = 0` and
    // `List(Int) -> Joined(Digits) -> Value = Int + base * …`. The laws of
    // the other operations speak of that value, which has no bound.
    fn valued(
        &self,
        op: &Operation,
        used: &mut [bool],
        done: &mut [bool],
    ) -> Result<Option<String>, String> {
        let [carrier] = &op.inputs[..] else {
            return Ok(None);
        };
        if self.root(carrier) != "List<Int>" || self.root(&op.output) != "Int" {
            return Ok(None);
        }
        let of = |t: Term| Call(op.name.clone(), vec![t]);
        // The list may say that it is one of the carrier.
        let find = |list: Term| {
            let told = of(Call(carrier.clone(), vec![list.clone()]));
            let plain = of(list);
            let mut laws = self.laws.iter();
            laws.position(|(l, _)| *l == plain || *l == told)
        };
        let (digit, rest) = (Name("Int".into()), Name(carrier.clone()));
        let one = Call("List".into(), vec![digit.clone()]);
        let nil = find(Call("List".into(), vec![]));
        let front = find(Call("Joined".into(), vec![one.clone(), rest.clone()]));
        let back = find(Call("Joined".into(), vec![rest.clone(), one]));
        let (Some(nil), Some(step)) = (nil, front.or(back)) else {
            return Ok(None);
        };
        let terms = |t: &Term| {
            let text = self.sum(t, op);
            text.ok_or(format!("{carrier}: {t} is no sum of products"))
        };
        let said = terms(&self.laws[step].1)?;
        let base = said
            .split([' ', '+', '*'])
            .filter_map(|w| w.parse::<i64>().ok());
        let base = base.max().filter(|b| *b > 1);
        let base = base.ok_or(format!("{carrier}: no base in {said}"))?;
        if self.laws[nil].1 != Number(0) {
            return Err(format!("{carrier}: no digit has to be worth 0"));
        }
        used[nil] = true;
        used[step] = true;
        let list = match front {
            Some(_) => format!("[Int] ++ {carrier}"),
            None => format!("{carrier} ++ [Int]"),
        };
        let mut view = format!(
            "{carrier} {{\n    [] = 0\n    {list} = {said}\n    Int = 0..{}",
            base - 1
        );
        // What a caller has to respect: a range, or another value.
        let mut most = BTreeMap::new();
        let mut ends: BTreeMap<String, (Option<i64>, Option<i64>)> = BTreeMap::new();
        for (i, (l, r)) in self.laws.iter().enumerate() {
            let (Call(test, args), true) = (l, *r == Call("True".into(), vec![])) else {
                continue;
            };
            match (&test[..], &args[..]) {
                ("Ge", [Name(n), Number(low)]) => ends.entry(n.clone()).or_default().0 = Some(*low),
                ("Le", [Name(n), Number(high)]) => {
                    ends.entry(n.clone()).or_default().1 = Some(*high)
                }
                ("Ge", [big, small]) => match (self.sum(big, op), self.sum(small, op)) {
                    (Some(big), Some(small)) => drop(most.insert(small, big)),
                    _ => continue,
                },
                _ => continue,
            }
            used[i] = true;
        }
        for (name, (low, high)) in ends {
            let end = |n: Option<i64>| n.map_or(String::new(), |n| n.to_string());
            view += &format!("\n    {name} = {}..{}", end(low), end(high));
        }
        let mut spec = vec![view + "\n}"];
        spec.extend(self.asked.take());
        for (at, other) in self.ops.iter().enumerate() {
            if std::ptr::eq(other, op) {
                done[at] = true;
                continue;
            }
            let mine =
                |t: &Term| matches!(t, Call(n, a) if *n == other.name && a.len() == other.arity());
            let mut lines = Vec::new();
            let (mut start, mut steps) = (None, None);
            for (i, (l, r)) in self.laws.iter().enumerate() {
                let subject = match l {
                    Call(v, a) if *v == op.name && a.len() == 1 && mine(&a[0]) => &a[0],
                    l if mine(l) && self.root(&other.output) == "Bool" => l,
                    _ => continue,
                };
                let Call(_, args) = subject else { continue };
                let plain = |t: &Term| matches!(t, Name(_) | Field(..));
                if args.iter().all(plain) {
                    let said = match r {
                        Call(lt, sides) if lt == "Lt" && std::ptr::eq(l, subject) => {
                            let sides = sides.iter().map(terms).collect::<Result<Vec<_>, _>>();
                            sides?.join(" < ")
                        }
                        // No list is worth less than 0.
                        Call(max, sides) if max == "Maximum" && sides[1] == Number(0) => {
                            let said = terms(&sides[0])?;
                            lines.push(format!("    {said} = 0.."));
                            said
                        }
                        r => terms(r)?,
                    };
                    lines.insert(0, format!("    F = {said}"));
                    lines.extend(args.iter().filter_map(|a| {
                        Some(format!("    {a} = 0..{}", most.get(&a.to_string())?))
                    }));
                } else if let [value, Call(m, n)] = &args[..] {
                    // By steps of one: nothing, then once more.
                    // `LimbsShift(0)` is 0.
                    let n = match &n[..] {
                        [Call(label, inner)] if label == m => inner,
                        _ => n,
                    };
                    match (m == &other.name, &n[..]) {
                        (true, [Number(0)]) if *r == of(value.clone()) => start = Some(value),
                        (true, [Call(sum, by)])
                            if sum == "Sum" && by[..] == [Name(m.clone()), Number(1)] =>
                        {
                            let before = of(Call(m.clone(), vec![value.clone(), Name(m.clone())]));
                            match r {
                                Call(p, by) if p == "Product" && by[0] == before => {
                                    steps = Some(format!("    F = {value} * {}^{m}", by[1]))
                                }
                                _ => return Err(format!("{}: cannot use {l} = {r}", other.head)),
                            }
                        }
                        _ => return Err(format!("{}: cannot use {l} = {r}", other.head)),
                    }
                } else {
                    continue;
                }
                used[i] = true;
            }
            if let (Some(_), Some(line)) = (start, steps) {
                lines.push(line);
            }
            if !lines.is_empty() {
                done[at] = true;
                spec.push(format!("{} {{\n{}\n}}", other.head, lines.join("\n")));
            }
        }
        // The value itself, for those that fit an Int.
        let (look, rest) = match front {
            Some(_) => (
                format!("{carrier} -> First"),
                format!("{carrier} -> Skip(1)"),
            ),
            None => (
                format!("{carrier} -> At({carrier} -> Length)"),
                format!("{carrier} -> Take({carrier} -> Length -> Difference(1))"),
            ),
        };
        Ok(Some(format!(
            "{}\n\n{} {{ {look} -> (\n* None {{ 0 }}\n* Some<Int> {{ Int -> Sum({rest} -> {carrier} -> {} -> Product({base})) }}\n) }}",
            self.module(&spec)?.trim(),
            op.head,
            op.name
        )))
    }

    // A sum of products, where a list stands for its value.
    fn sum(&self, t: &Term, value: &Operation) -> Option<String> {
        match t {
            Name(n) if self.root(n) == "Int" => Some(n.clone()),
            Number(n) => Some(n.to_string()),
            Call(v, a) if *v == value.name && a.len() == 1 => match &a[0] {
                a @ (Name(_) | Field(..)) => Some(a.to_string()),
                _ => None,
            },
            Call(op, a) if a.len() == 2 => {
                let (x, y) = (self.sum(&a[0], value)?, self.sum(&a[1], value)?);
                let one = |t: &str| !t.contains(" + ") && !t.contains(" - ");
                match &op[..] {
                    "Sum" => Some(format!("{x} + {y}")),
                    "Difference" if one(&y) => Some(format!("{x} - {y}")),
                    "Product" if one(&x) && y.parse::<i64>().is_ok() => Some(format!("{y} * {x}")),
                    "Product" if one(&x) && one(&y) => Some(format!("{x} * {y}")),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // The types whose texts are told by their shapes, and what tells them.
    fn shapes(&self, used: &mut [bool]) -> Result<(Shapes<'_>, Vec<usize>), String> {
        let mut shapes = Shapes {
            laws: self,
            texts: BTreeMap::new(),
            bytes: BTreeMap::new(),
            lists: BTreeMap::new(),
        };
        for ty in self.bounds.keys().filter(|ty| !self.bounds[*ty].is_empty()) {
            if let Some(set) = self.bytes(ty) {
                shapes.bytes.insert(ty.clone(), set);
            }
        }
        // The texts of other files that those of this one hold.
        let mut asked: Vec<String> = Vec::new();
        for op in &self.ops {
            for text in self.raw.iter().filter_map(|(l, _)| shape(l, &op.name)) {
                asked.extend(op.inputs.iter().cloned());
                asked.extend(holes_of(&pieces(text, &op.head)?));
            }
        }
        while let Some(name) = asked.pop() {
            let known = self.texts.get(&name).filter(|all| !all.is_empty());
            if let (Some(all), false) = (known, shapes.texts.contains_key(&name)) {
                asked.extend(all.iter().flat_map(|shape| holes_of(shape)));
                shapes.texts.insert(name, all.clone());
            }
        }
        let mut found = Vec::new();
        for (at, op) in self.ops.iter().enumerate() {
            let [input] = &op.inputs[..] else { continue };
            let some = op.wrapped();
            let root = self.root(&op.name);
            if let (true, Some(some)) = (input == "String" && root == "String", some) {
                let mut all = Vec::new();
                for (i, (l, r)) in self.raw.iter().enumerate() {
                    let Some(text) = shape(l, &op.name) else {
                        continue;
                    };
                    let same = argument(r, some).is_some_and(|t| emit(t) == emit(text));
                    if same {
                        used[i] = true;
                        all.push(pieces(text, &op.head)?);
                    }
                }
                if !all.is_empty() {
                    shapes.texts.insert(op.name.clone(), all);
                    found.push(at);
                }
            } else if op.inputs[0] == "Int" && some == Some("Some") && root == "Int" {
                if let Some(set) = self.bytes(&op.name) {
                    shapes.bytes.insert(op.name.clone(), set);
                }
            }
        }
        Ok((shapes, found))
    }

    // Texts told by their shapes: `` `{Digit}{Digits}` -> Digits = `…` ->
    // Some ``. A hole stands for any text of its type, and a text of no
    // shape is None. What is read from one shape may also be a list, whose
    // entries are the texts of some of the holes.
    fn shaped(&self, used: &mut [bool], done: &mut [bool]) -> Result<Option<String>, String> {
        let (mut shapes, mut found) = self.shapes(used)?;
        let mut any = false;
        for (at, op) in self.ops.iter().enumerate() {
            let [input] = &op.inputs[..] else { continue };
            if self.root(input) != "String" || !self.root(&op.name).starts_with("List<") {
                continue;
            }
            let mut all = Vec::new();
            for (i, (l, r)) in self.raw.iter().enumerate() {
                let Some(text) = shape(l, &op.name) else {
                    continue;
                };
                let value = match op.wrapped() {
                    None => Some(r),
                    Some(some) => argument(r, some),
                };
                let Some(value) = value else { continue };
                let said = Term::new(value)?;
                used[i] = true;
                all.push((pieces(text, &op.head)?, said));
            }
            if !all.is_empty() {
                shapes.lists.insert(op.name.clone(), all);
                found.push(at);
            }
        }
        // What the law of any other text gives.
        let others = |op: &Operation, used: &mut [bool]| {
            let any = |e: &Expr| matches!(e, Expr::Ident(n) if n.name == op.inputs[0]);
            let of = |(l, _): &(Expr, Expr)| argument(l, &op.name).is_some_and(any);
            let at = self.raw.iter().position(of)?;
            used[at] = true;
            let mut value = self.raw[at].1.clone();
            put(&mut value, &op.inputs[0], "String");
            Some(value)
        };
        // Without that law a text is refused by saying where it stopped being
        // one, and what was expected there.
        let refused = |op: &Operation| {
            let of = format!("Result<{}, ", op.name);
            let error = op.output.strip_prefix(&of)?.strip_suffix('>')?;
            (self.root(error) == "String").then(|| error.to_string())
        };
        let (mut spec, mut heads, mut checks) = (Vec::new(), Vec::new(), Vec::new());
        let mut told = false;
        for (at, op) in self.ops.iter().enumerate() {
            let [input] = &op.inputs[..] else { continue };
            if found.contains(&at) || self.root(input) != "String" {
                continue;
            }
            let mut rows = Vec::new();
            for (i, (l, r)) in self.raw.iter().enumerate() {
                if let Some(text) = shape(l, &op.name) {
                    if !used[i] {
                        rows.push((pieces(text, &op.head)?, r.clone(), emit(text)));
                    }
                }
            }
            // Any text is empty, or a text and a byte.
            let any_text = vec![vec![], pieces_of(&["String", "Byte"])];
            let by_byte = input == "String" && rows.iter().any(|r| r.0 == any_text[1]);
            let known = by_byte.then_some(&any_text).or(shapes.texts.get(input));
            let holes =
                |r: &(Vec<Shape>, Expr, String)| (r.0.iter()).any(|s| matches!(s, Shape::Hole(..)));
            if known.is_none() {
                if let Some(set) = shapes.peeled(op, &rows) {
                    let whole = others(op, used).map(|e| emit(&e));
                    if whole.as_deref() != Some("String") {
                        return Err(format!("{}: no law says when to stop", op.head));
                    }
                    for (i, (l, _)) in self.raw.iter().enumerate() {
                        used[i] |= shape(l, &op.name).is_some();
                    }
                    done[at] = true;
                    let name = &op.name;
                    spec.push(format!("{name}From = Int"));
                    spec.push(format!("{name}To = Int"));
                    spec.push(format!(
                        "Int * String => {name}From {{\n    Prefix = ({set})*\n}}"
                    ));
                    spec.push(format!(
                        "Position * String => {name}To {{\n    Suffix = ({set})*\n}}"
                    ));
                    heads.push(format!("{} {{ 1 -> {name}From({input}) -> Gt({input} -> Length) -> (\n* False {{ {input} -> Substring(1 -> {name}From({input}) -> From * {input} -> Length -> Position -> {name}To({input}) -> To) }}\n* True {{ \"\" }}\n) }}", op.head));
                    continue;
                }
            }
            if rows.is_empty() || (known.is_none() && !rows.iter().any(holes)) {
                continue;
            }
            // Every shape of the input has its law, or one says the rest.
            let other = others(op, used);
            let missing = known.map(|all| all.iter().find(|s| !rows.iter().any(|r| r.0 == **s)));
            let strange =
                |r: &&(Vec<Shape>, Expr, String)| known.is_some_and(|known| !known.contains(&r.0));
            let error = refused(op).filter(|_| other.is_none() && known.is_none());
            match (&other, missing, rows.iter().find(strange)) {
                (Some(_), ..) | (None, Some(None), None) => {}
                _ if error.is_some() || known.is_none() && op.wrapped() == Some("Some") => {}
                (_, Some(Some(shape)), _) => {
                    return Err(format!("{}: no law speaks of {}", op.head, quoted(shape)))
                }
                (_, _, Some(row)) => {
                    return Err(format!("{}: {} is no shape of {input}", op.head, row.2))
                }
                _ => return Err(format!("{}: no law speaks of any other {input}", op.head)),
            }
            let text = |s: &Shape| matches!(s, Shape::Hole(n, _) if n == "String");
            any |= rows.iter().any(|r| r.0.iter().any(text));
            for (i, (l, _)) in self.raw.iter().enumerate() {
                used[i] |= shape(l, &op.name).is_some();
            }
            done[at] = true;
            let mut rest = other.as_ref().map(emit);
            if known.is_none() {
                rest = rest.or(op.wrapped().map(|_| "None()".to_string()));
            }
            if known.is_none() || other.is_some() {
                // No text may have two of the shapes.
                let all = rows.iter().map(|r| r.0.clone()).collect();
                let text = shapes.choice(all)?.join(" ");
                let name = &op.name;
                let to = match &error {
                    Some(error) => {
                        told = true;
                        rest = Some(format!("String -> {name}Shapes -> (\n* ParseFail {{ ParseFail.String -> {error} -> Err }}\n* ParsePos {{ {error}(\"too large for an Int\") -> Err }}\n)"));
                        &mut spec
                    }
                    None => &mut checks,
                };
                to.push(format!("{name}Shapes = ParseStep"));
                to.push(format!(
                    "String => {name}Shapes {{\n    Whole = {text}\n    Failure = \"\"\n}}"
                ));
            }
            heads.push(self.told(op, &rows, rest, &mut spec)?);
        }
        if any {
            spec.push("StringRead = ParseStep".into());
            spec.push(
                "Int * String => StringRead {\n    Prefix = 0..255*\n    Failure = \"\"\n}".into(),
            );
        }
        for at in &found {
            done[*at] = true;
            let op = &self.ops[*at];
            let (head, name, input) = (&op.head, &op.name, &op.inputs[0]);
            let other = others(op, used).map(|e| emit(&e));
            let error = refused(op).filter(|_| other.is_none());
            told |= error.is_some();
            if other.is_none() && error.is_none() && op.wrapped() == Some("Ok") {
                return Err(format!("{head}: no law speaks of any other {input}"));
            }
            if let (None, None, Some(rows)) = (&other, op.wrapped(), shapes.lists.get(name)) {
                let all = shapes.texts.get(input).map_or(&[][..], |all| all);
                let said = |s: &&Vec<Shape>| rows.iter().any(|(row, _)| row == *s);
                match all.iter().find(|s| !said(s)) {
                    Some(shape) => {
                        return Err(format!("{head}: no law speaks of {}", quoted(shape)))
                    }
                    None if all.is_empty() => {
                        return Err(format!("{head}: no law speaks of any other {input}"))
                    }
                    None => {}
                }
            }
            let some = op.wrapped().unwrap_or("Some");
            if shapes.texts.contains_key(name) {
                let none = other
                    .or(error.map(|e| format!("ParseFail.String -> {e} -> Err")))
                    .unwrap_or("None()".into());
                heads.push(format!("{head} {{ String -> {name}Whole -> (\n* ParseFail {{ {none} }}\n* ParsePos {{ String -> {some} }}\n) }}"));
                continue;
            }
            let text = shapes.list(name)?;
            spec.push(format!("{name}Refused = String"));
            spec.push(format!("{name}Read = {}", self.root(name)));
            spec.push(format!(
                "String => Result<{name}Read, {name}Refused> {{\n    Whole = {text}\n    Failure = \"\"\n}}"
            ));
            let whole = match input == "String" {
                true => "String".into(),
                false => format!("{input} -> String"),
            };
            let (none, some) = match op.output == op.name {
                true => (
                    other.unwrap_or(format!("List() -> {name}")),
                    format!("{name}Read -> {name}"),
                ),
                false => {
                    let mut none = other
                        .or(error.map(|e| format!("{name}Refused.String -> {e} -> Err")))
                        .unwrap_or("None()".into());
                    if input != "String" && none.contains("String ") && !none.contains("Refused.") {
                        none = format!("{input} -> String -> ( * String {{ {none} }} )");
                    }
                    (none, format!("{name}Read -> {name} -> {some}"))
                }
            };
            heads.push(format!("{head} {{ {whole} -> {name}Read -> (\n* Err<{name}Refused> {{ {none} }}\n* Ok<{name}Read> {{ {some} }}\n) }}"));
        }
        for name in shapes.texts.keys() {
            let text = shapes.text(name)?;
            // What is kept has to say where it starts.
            let kept = format!("[{name}Read]");
            let sure = shapes.sure(name) && !spec.iter().any(|s| s.contains(&kept));
            let (ty, fail) = match sure {
                true => ("Int", ""),
                false => ("ParseStep", "\n    Failure = \"\""),
            };
            spec.push(format!("{name}Read = {ty}"));
            spec.push(format!("{name}Whole = ParseStep"));
            spec.push(format!(
                "Int * String => {name}Read {{\n    Prefix = {text}{fail}\n}}"
            ));
            spec.push(format!(
                "String => {name}Whole {{\n    Whole = {name}Read\n    Failure = \"\"\n}}"
            ));
        }
        for (name, set) in &shapes.bytes {
            let name = self.read(name);
            let set = set.iter().map(u8::to_string).collect::<Vec<_>>();
            spec.push(format!("{name} = ParseStep"));
            spec.push(format!(
                "Int * String => {name} {{\n    Prefix = {}\n    Failure = \"\"\n}}",
                set.join(" + ")
            ));
        }
        if heads.is_empty() {
            return Ok(None);
        }
        if told {
            for block in &mut spec {
                *block = block.replace("Failure = \"\"", "Failure = expected");
            }
        }
        self.module(&[spec.clone(), checks].concat())?;
        Ok(Some(format!(
            "{}\n\n{}",
            self.module(&spec)?.trim(),
            heads.join("\n\n")
        )))
    }

    // What each shape of a text gives. The fixed ones are told apart at
    // once, the others by reading their holes.
    fn told(
        &self,
        op: &Operation,
        rows: &[(Vec<Shape>, Expr, String)],
        other: Option<String>,
        spec: &mut Vec<String>,
    ) -> Result<String, String> {
        let (name, input) = (&op.name, &op.inputs[0]);
        if (rows.iter()).any(|r| matches!(&r.0[..], [Shape::Hole(n, _), _] if n == input)) {
            return self.counted(op, rows);
        }
        let (mut fixed, mut open) = (Vec::new(), Vec::new());
        for (shape, value, text) in rows {
            match shape.iter().any(|s| matches!(s, Shape::Hole(..))) {
                false => fixed.push(format!("* {text} {{ {} }}", emit(value))),
                true => open.push((shape, value)),
            }
        }
        let mut heads = String::new();
        let mut rest = other.unwrap_or_default();
        for (at, (shape, value)) in open.iter().enumerate().rev() {
            let case = format!("{name}Shape{}", at + 1);
            let (value_said, mut value) = (*value, (*value).clone());
            elide(&mut value, &op.output);
            let (mut text, mut given, mut taken) = (Vec::new(), Vec::new(), Vec::new());
            for piece in *shape {
                let Shape::Hole(ty, number) = piece else {
                    text.push(piece.clone());
                    continue;
                };
                let alias = format!("{case}{ty}{}", number.as_deref().unwrap_or(""));
                let hole = match number {
                    Some(n) => format!("{ty}.{n}"),
                    None => ty.clone(),
                };
                let before = emit(&value);
                put(&mut value, &hole, &alias);
                if emit(&value) == before {
                    text.push(Shape::As(self.read(ty)));
                    continue;
                }
                text.push(Shape::As(format!("[{}]", self.read(ty))));
                heads += &format!("{alias} = {ty}\n\n");
                let part = format!("{case} -> At({}) -> {name}Part", given.len() + 1);
                given.push(match self.root(ty) == "Int" {
                    true => format!("{part} -> ByteAt(1) -> {name}PartByte -> {alias}"),
                    false => format!("{part} -> {alias}"),
                });
                taken.push(alias);
            }
            spec.push(format!("{case}Refused = String"));
            spec.push(format!("{case} = List<String>"));
            let shapes = Shapes {
                laws: self,
                texts: BTreeMap::new(),
                bytes: BTreeMap::new(),
                lists: BTreeMap::new(),
            };
            spec.push(format!(
                "String => Result<{case}, {case}Refused> {{\n    Whole = {}\n    Failure = \"\"\n}}",
                shapes.sequence(&text)?.join(" ")
            ));
            // What another constructor gives is a plain number or text here.
            let other = match &value {
                Expr::Ident(_) => true,
                Expr::MethodCall { method, .. } => self.types.contains_key(&method.name),
                _ => false,
            };
            let said = match (&self.root(&op.output)[..], emit(&value)) {
                ("Int", said) if other => format!("{said} -> Sum(0)"),
                ("String", said) if other => format!("`{{{said}}}`"),
                (_, said) => said,
            };
            heads += &format!(
                "{case}Value = {}\n\n{} => {case}Value {{ {} }}\n\n",
                op.output,
                match &taken[..] {
                    [] => "Unit".into(),
                    all => all.join(" * "),
                },
                said
            );
            let call = match &given[..] {
                [one] => format!("{one} -> {case}Value -> {case}Read"),
                [first, more @ ..] => {
                    format!("{first} -> {case}Value({}) -> {case}Read", more.join(" * "))
                }
                [] => format!("{case}Value() -> {case}Read"),
            };
            let fits = self.fits(op, &case, shape, value_said, &mut heads);
            // A text of the type that has no other shape has the last one.
            let other = match rest.is_empty() {
                true => format!("List() -> {case} -> {case}Read"),
                false => rest.clone(),
            };
            let kept = match fits && !rest.is_empty() {
                true => format!("{case} -> {case}Fits -> (\n* False {{ {other} }}\n* True {{ {case} -> {case}Read }}\n)"),
                false => format!("{case} -> {case}Read"),
            };
            heads += &format!(
                "{case}Read = {}

{case} => {case}Read {{ {call} }}

",
                op.output
            );
            rest = format!(
                "String -> {case} -> (
* Err<{case}Refused> {{ {other} }}
* Ok<{case}> {{ {kept} }}
)"
            );
        }
        if !open.is_empty() {
            heads += &format!("{name}Part = String\n\n(Option<String>) => {name}Part {{ Option -> (\n* None {{ \"\" }}\n* Some<String> {{ String }}\n) }}\n\n{name}PartByte = Int\n\n(Option<Byte>) => {name}PartByte {{ Option -> (\n* None {{ 0 }}\n* Some<Byte> {{ Byte }}\n) }}\n\n");
        }
        if rest.is_empty() {
            // The last fixed text is what is left.
            let last = fixed.pop().ok_or(format!("{}: no law", op.head))?;
            let (_, value) = last.split_once(" { ").expect("an arm");
            rest = value.trim_end_matches(" }").to_string();
        }
        let body = match fixed.is_empty() {
            true => rest,
            false => format!(
                "String -> (\n{}\n* String {{ {rest} }}\n)",
                fixed.join("\n")
            ),
        };
        Ok(format!("{heads}{name}Told = {}\n\nString => {name}Told {{ {body} }}\n\n{} {{ {input} -> String -> {name}Told }}", op.output, op.head))
    }

    // Laws speak of numbers, and an Int has an end: a text of digits worth
    // more is read as no Int, though the sum would come back around. Tells
    // whether that can be, and how to know.
    fn fits(
        &self,
        op: &Operation,
        case: &str,
        shape: &[Shape],
        value: &Expr,
        heads: &mut String,
    ) -> bool {
        let worth = op.wrapped().and_then(|some| argument(value, some));
        let worth = worth.and_then(|v| linear(&Term::new(v).ok()?));
        let Some((0, terms)) = worth.filter(|_| self.root(&op.name) == "Int") else {
            return false;
        };
        let [(sign @ (1 | -1), Call(worth, args))] = &terms[..] else {
            return false;
        };
        let [Name(hole)] = &args[..] else {
            return false;
        };
        let reads = |o: &&Operation| o.name == *worth && o.inputs == [hole.clone()];
        let digits = self.ops.iter().find(reads);
        let Some(Digits { base, .. }) = digits.and_then(|d| self.digits(op, d).ok()) else {
            return false;
        };
        let kept = shape
            .iter()
            .filter(|s| matches!(s, Shape::Hole(..)))
            .count();
        if kept != 1 {
            return false;
        }
        // Going by negative numbers reaches the least Int too.
        let end = match sign {
            1 => format!("{case}Below -> Lt(0 -> Difference(9223372036854775807)) -> Not"),
            _ => "True()".into(),
        };
        let safe = (1..).take_while(|n| base.checked_pow(*n).is_some()).count();
        *heads += &format!(
            "{case}Digits = {hole}

{case}Below = Int

{case}Fits = Bool

{case} => {case}Fits {{ {case} -> At(1) -> {name}Part -> String -> Length -> Le({safe}) -> (
* False {{ 0 -> {case}Below -> {case}Fits(1 -> {name}At * {case} -> At(1) -> {name}Part -> String) }}
* True {{ True() }}
) }}

{name}At * {case}Below * String => {case}Fits {{ String -> ByteAt({name}At) -> (
* None {{ {end} }}
* Some<Byte> {{ {case}Below -> Product({base}) -> Difference(Byte -> String -> {case}Digits -> {worth}) -> {case}Next({name}At * {case}Below * String) }}
) }}

{case}Next = Bool

Int * {name}At * {case}Below * String => {case}Next {{ Int -> Quotient({base}) -> Eq({case}Below) -> (
* False {{ False() }}
* True {{ Int -> {case}Below -> {case}Fits({name}At -> Sum(1) -> {name}At * String) }}
) }}

",
            name = op.name
        );
        if !heads.contains(&format!("{}At = Int\n", op.name)) {
            *heads += &format!("{}At = Int\n\n", op.name);
        }
        true
    }

    // `{X}{Digit}` from what `X` gives: one byte after the other.
    fn counted(
        &self,
        op: &Operation,
        rows: &[(Vec<Shape>, Expr, String)],
    ) -> Result<String, String> {
        let (name, input, output) = (&op.name, &op.inputs[0], &op.output);
        let wrong = |r: &(Vec<Shape>, Expr, String)| {
            format!("{}: cannot use {} = {}", op.head, r.2, emit(&r.1))
        };
        let byte = |s: &Shape| match s {
            Shape::Hole(n, None) if self.root(n) == "Int" => Some(n.clone()),
            Shape::Hole(n, None) if self.single(n) => Some(n.clone()),
            _ => None,
        };
        // A digit of several shapes is a text of one byte.
        let mut digits = rows.iter().filter_map(|r| byte(r.0.last()?));
        let digit = digits.find(|n| self.root(n) == "String");
        let (held, handed) = match &digit {
            Some(digit) => (digit.as_str(), format!("String -> {name}Byte")),
            None => ("Int", format!("{name}Byte")),
        };
        let (mut start, mut step) = (None, None);
        for row in rows {
            let (mut value, slot) = (row.1.clone(), &mut start);
            let (slot, body) = match &row.0[..] {
                [] => (slot, format!("Unit => {name}First {{ {} }}", emit(&value))),
                [one] => {
                    let of = byte(one).ok_or(wrong(row))?;
                    put(&mut value, &of, &format!("{name}Byte"));
                    let mut body = emit(&value);
                    // The digit as it is, a number of another type.
                    if body == format!("{name}Byte") && self.root(output) == "Int" {
                        body += " -> Sum(0)";
                    }
                    (slot, format!("{name}Byte => {name}First {{ {body} }}"))
                }
                [Shape::Hole(_, None), last] => {
                    let of = byte(last).ok_or(wrong(row))?;
                    put(
                        &mut value,
                        &format!("{input} -> {name}"),
                        &format!("{name}Before"),
                    );
                    put(&mut value, &of, &format!("{name}Byte"));
                    if Term::new(&value)?.mentions(input) {
                        return Err(wrong(row));
                    }
                    let body = emit(&value);
                    (
                        &mut step,
                        format!("{name}Before * {name}Byte => {name}Next {{ {body} }}"),
                    )
                }
                _ => return Err(wrong(row)),
            };
            if slot.replace((row.0.len(), body)).is_some() {
                return Err(wrong(row));
            }
        }
        let missing = format!("{}: no law gives its first value", op.head);
        let (Some((from, first)), Some((_, step))) = (start, step) else {
            return Err(missing);
        };
        let begin = match from {
            0 => format!("{name}First() -> {name}Start"),
            _ => format!("String -> ByteAt(1) -> (\n* None {{ 0 -> Byte -> {handed} -> {name}First -> {name}Start }}\n* Some<Byte> {{ Byte -> {handed} -> {name}First -> {name}Start }}\n)"),
        };
        let types = ["Before", "First", "Next", "Rest", "Start"];
        let types = types.map(|t| format!("{name}{t} = {output}\n\n")).concat();
        Ok(format!(
            r#"{types}{name}At = Int

{name}Byte = {held}

{first}

{step}

{name}At * {name}Before * String => {name}Rest {{ String -> ByteAt({name}At) -> (
* None {{ {name}Before }}
* Some<Byte> {{ {name}Before -> {name}Next(Byte -> {handed}) -> {name}Before -> {name}Rest({name}At -> Sum(1) -> {name}At * String) }}
) }}

String => {name}Start {{ {begin} }}

{} {{ {input} -> String -> {name}Start -> {name}Before -> {name}Rest({name}At({}) * {input} -> String) -> {name} }}"#,
            op.head,
            from + 1
        ))
    }

    // Whether every text of a type is one byte.
    fn single(&self, ty: &str) -> bool {
        let mut read = self.ops.iter().filter(|o| o.name == ty);
        let read = read.find(|o| o.inputs == ["String"]);
        let rows = read.and_then(|o| self.rows(o).ok()).unwrap_or_default();
        let one = |(shape, _): &(Vec<Shape>, Term)| match &shape[..] {
            [Shape::Byte(_)] => true,
            [Shape::Hole(n, None)] => self.root(n) == "Int",
            _ => false,
        };
        !rows.is_empty() && rows.iter().all(one)
    }

    // A text written block by block: `{Byte.1}{Byte.2}{String}` gives what
    // the bytes give, then what `String` gives. The other laws say what the
    // last bytes give when there are too few for a block.
    fn blocks<'a>(
        &'a self,
        op: &'a Operation,
        used: &mut [bool],
    ) -> Result<Option<Blocks<'a>>, String> {
        let head = &op.head;
        if op.inputs != ["String"] || op.output != op.name || self.root(&op.name) != "String" {
            return Ok(None);
        }
        let itself = format!("String -> {}", op.name);
        let itself = |e: &Expr| Term::new(e).is_ok_and(|t| t.to_string() == itself);
        let rest = Shape::Hole("String".into(), None);
        let (mut block, mut ends, mut laws) = (None, Vec::new(), Vec::new());
        for (i, (l, r)) in self.raw.iter().enumerate() {
            let Some(text) = shape(l, &op.name) else {
                continue;
            };
            let mut shape = pieces(text, head)?;
            let more = shape.last() == Some(&rest);
            shape.truncate(shape.len() - usize::from(more));
            if (shape.iter()).any(|s| !matches!(s, Shape::Hole(n, _) if n == "Byte")) {
                return Ok(None);
            }
            laws.push(i);
            if !more {
                ends.push((shape, r.clone()));
                continue;
            }
            let value = match r {
                Expr::FormatLit { parts, span } => match &parts[..] {
                    [parts @ .., FormatLitPart::Interp(last)] if itself(last) => Expr::FormatLit {
                        parts: parts.to_vec(),
                        span: *span,
                    },
                    _ => return Ok(None),
                },
                Expr::MethodCall {
                    receiver,
                    method,
                    args,
                    ..
                } if method.name == "Joined" && matches!(&args[..], [one] if itself(one)) => {
                    (**receiver).clone()
                }
                _ => return Ok(None),
            };
            if shape.is_empty() || block.replace((shape, value)).is_some() {
                return Ok(None);
            }
        }
        let Some(block) = block else { return Ok(None) };
        ends.sort_by_key(|e| e.0.len());
        for left in 0..block.0.len() {
            if ends.get(left).is_none_or(|e| e.0.len() != left) {
                let number = |n: usize| (left > 1).then(|| n.to_string());
                let bytes = (1..=left).map(|n| Shape::Hole("Byte".into(), number(n)));
                let shape = quoted(&bytes.collect::<Vec<_>>());
                return Err(format!("{head}: no law speaks of {shape}"));
            }
        }
        if let Some((shape, _)) = ends.get(block.0.len()) {
            return Err(format!("{head}: two laws speak of {}", quoted(shape)));
        }
        laws.into_iter().for_each(|i| used[i] = true);
        Ok(Some(Blocks { op, block, ends }))
    }

    // What the blocks and the end give, from the bytes at their place.
    fn forwards(&self, blocks: &Blocks) -> String {
        let name = &blocks.op.name;
        let length = blocks.block.0.len();
        let mut heads = String::new();
        let mut given = |part: &str, (shape, value): &(Vec<Shape>, Expr)| {
            let mut value = value.clone();
            let (mut all, mut bytes) = (Vec::new(), Vec::new());
            for (at, hole) in shape.iter().enumerate() {
                let alias = format!("{name}{part}{}", at + 1);
                put(
                    &mut value,
                    spelt(std::slice::from_ref(hole)).trim_matches(['`', '{', '}']),
                    &alias,
                );
                heads += &format!("{alias} = Byte\n\n");
                bytes.push(format!(
                    "String -> ByteAt({name}At -> Sum({at})) -> {name}Byte -> {alias}"
                ));
                all.push(alias);
            }
            let inputs = match all.is_empty() {
                true => "Unit".into(),
                false => all.join(" * "),
            };
            heads += &format!(
                "{name}{part} = String\n\n{inputs} => {name}{part} {{ {} }}\n\n",
                emit(&value)
            );
            match &bytes[..] {
                [] => format!("`{{{name}{part}()}}`"),
                [one] => format!("`{{{one} -> {name}{part}}}`"),
                [first, rest @ ..] => {
                    format!("`{{{first} -> {name}{part}({})}}`", rest.join(" * "))
                }
            }
        };
        let block = given("Block", &blocks.block);
        let ends = blocks.ends.iter().enumerate();
        let ends = ends.map(|(left, end)| given(&format!("End{left}"), end));
        let mut ends = ends.collect::<Vec<_>>();
        let last = ends.pop().expect("a last end");
        let end = match ends.is_empty() {
            true => last,
            false => {
                let arms = ends.iter().enumerate();
                let arms = arms.map(|(left, end)| format!("* {left} {{ {end} }}\n"));
                format!(
                    "String -> Length -> Remainder({length}) -> (\n{}* Int {{ {last} }}\n)",
                    arms.collect::<String>()
                )
            }
        };
        format!(
            "{heads}{name}Byte = Int\n\n\
             (Option<Byte>) => {name}Byte {{ Option -> (\n* None {{ 0 }}\n* Some<Byte> {{ Byte }}\n) }}\n\n\
             {name}End = String\n\n{name}At * String => {name}End {{ {end} }}\n\n\
             {}{} {{ {} -> Joined(String -> Length -> Quotient({length}) -> Product({length}) -> Sum(1) -> {name}At -> {name}End(String)) }}",
            halves(name, length, &block),
            blocks.op.head,
            spans(name, &format!("Quotient({length})"))
        )
    }

    // `String -> Text -> Read = Ok(String)`: what a text written block by
    // block came from. The digits of each block are read back as a number,
    // and the bytes are the digits of that number in base 256. A text that
    // is not what its bytes write is refused.
    fn unblocked(
        &self,
        op: &Operation,
        blocks: &[Blocks],
        used: &mut [bool],
    ) -> Result<Option<String>, String> {
        let (name, head) = (&op.name, &op.head);
        let ([input], Some(some)) = (&op.inputs[..], op.wrapped()) else {
            return Ok(None);
        };
        let Some((law, blocks)) = blocks.iter().find_map(|b| {
            let (law, reader) = self.reader(b.op)?;
            std::ptr::eq(reader, op).then_some((law, b))
        }) else {
            return Ok(None);
        };
        used[law] = true;
        let mut heads = String::new();
        let block = self.unwritten(op, "Block", &blocks.block, &mut heads)?;
        let length = block.0.len();
        let mut ends = Vec::new();
        for (left, end) in blocks.ends.iter().enumerate() {
            ends.push(self.unwritten(op, &format!("End{left}"), end, &mut heads)?);
        }
        // The end is known by its length and its fixed bytes. No other end,
        // and no block, may look like it.
        let fixed = |sets: &[Vec<u8>]| sets.iter().filter(|s| s.len() == 1).count();
        ends.sort_by_key(|(sets, _)| (std::cmp::Reverse(fixed(sets)), sets.len()));
        for (i, (one, _)) in ends.iter().enumerate() {
            for (other, _) in &ends[i + 1..] {
                if one.len() % length != other.len() % length {
                    continue;
                }
                // From the last byte back, where the blocks go on for ever.
                let far = one.len().max(other.len());
                let byte = |sets: &[Vec<u8>], back: usize| match back < sets.len() {
                    true => sets[sets.len() - 1 - back].clone(),
                    false => block.0[length - 1 - (back - sets.len()) % length].clone(),
                };
                let apart = (0..far).any(|back| {
                    let (a, b) = (byte(one, back), byte(other, back));
                    a.len() == 1 && back < one.len() && !b.contains(&a[0])
                });
                if !apart {
                    return Err(format!("{head}: two texts may be written alike"));
                }
            }
        }
        // The message of a refused text, and what becomes of it.
        let error = op.output.strip_prefix(&format!("Result<{name}, "));
        let error = error.map(|e| e.trim_end_matches('>'));
        if error.is_some_and(|e| self.root(e) != "String") {
            return Err(format!("{head}: no law speaks of any other {input}"));
        }
        let refused = |said: &str| match error {
            None => "None()".to_string(),
            Some(error) => format!("{said} -> {error} -> Err"),
        };
        let mut body = String::new();
        for (n, (sets, value)) in ends.iter().enumerate().rev() {
            let size = sets.len();
            let case = format!("{name}Case{}", n + 1);
            let mut said = spans(name, &format!("Difference({size}) -> Quotient({length})"));
            if size > 0 {
                said += &format!(
                    " -> Joined(String -> Length -> Difference({}) -> {name}At -> {value}(String))",
                    size - 1
                );
            }
            let (right, wanted) = placed(name, &format!("{name}Right{}", n + 1), &block.0, sets);
            heads += &format!(
                "{case} = {0}\n\n{case}Built = String\n\n{case}Wrong = String\n\n\
                 String => {case}Built {{ `{{{said}}}` }}\n\n\
                 {name}At * String => {case}Wrong {{ {name}At -> Gt(String -> Length) -> (\n\
                 * False {{ String -> ByteAt({name}At) -> {name}Byte -> {name}Right{1}({name}At -> Difference(String -> Length) -> Sum({size}) -> {name}Place * {name}At) -> (\n\
                 * False {{ `expected {{{name}At -> Difference(String -> Length) -> Sum({size}) -> {name}Place -> {name}Wanted{1}({name}At)}} at {{{name}At}}` }}\n\
                 * True {{ {name}At -> Sum(1) -> {name}At -> {case}Wrong(String) }}\n) }}\n\
                 * True {{ String -> Length -> Difference({size}) -> Remainder({length}) -> Eq(0) -> (\n\
                 * False {{ `expected more at {{{name}At}}` }}\n* True {{ \"\" }}\n) }}\n) }}\n\n\
                 {name}Right{1} = Bool\n\n{name}Wanted{1} = String\n\n\
                 {name}At * {name}Byte * {name}Place => {name}Right{1} {{ {right} }}\n\n\
                 {name}At * {name}Place => {name}Wanted{1} {{ {wanted} }}\n\n\
                 String => {case} {{ 1 -> {name}At -> {case}Wrong(String) -> String -> (\n\
                 * \"\" {{ String -> {case}Built -> {name}Built -> {name}Checked(String) }}\n* String {{ {2} }}\n) }}\n\n",
                op.output,
                n + 1,
                refused("String")
            );
            if body.is_empty() {
                body = format!("String -> {case} -> {name}Unwritten");
                continue;
            }
            let mut test = format!(
                "String -> Length -> Remainder({length}) -> Eq({})",
                size % length
            );
            for (at, set) in sets.iter().enumerate().filter(|(_, set)| set.len() == 1) {
                test += &format!(
                    " -> And(String -> ByteAt(String -> Length -> Difference({})) -> {name}Byte -> Eq({}))",
                    size - 1 - at,
                    set[0]
                );
            }
            body = format!("{test} -> (\n* False {{ {body} }}\n* True {{ String -> {case} -> {name}Unwritten }}\n)");
        }
        let writer = &blocks.op.name;
        Ok(Some(format!(
            "{heads}{name}Built = String\n\n{name}Byte = Int\n\n{name}Place = Int\n\n\
             (Option<Byte>) => {name}Byte {{ Option -> (\n* None {{ 0 }}\n* Some<Byte> {{ Byte }}\n) }}\n\n\
             {}{name}Checked = {}\n\n\
             {name}Built * String => {name}Checked {{ {name}Built -> {writer} -> String -> Eq(String) -> (\n* False {{ {} }}\n* True {{ {name}Built -> {name} -> {some} }}\n) }}\n\n\
             {name}Unwritten = {}\n\n\
             String => {name}Unwritten {{ {body} }}\n\n\
             {head} {{ {input} -> String -> {name}Unwritten }}",
            halves(name, length, &format!("`{{{name}At -> {}(String)}}`", block.1)),
            op.output,
            refused("\"no text is written this way\""),
            op.output,
        )))
    }

    // One block read back: the bytes that each place may hold, and the
    // constructor that gives what was written there.
    fn unwritten(
        &self,
        op: &Operation,
        part: &str,
        (shape, value): &(Vec<Shape>, Expr),
        heads: &mut String,
    ) -> Result<(Vec<Vec<u8>>, String), String> {
        let head = &op.head;
        let part = format!("{}{part}", op.name);
        let parts = match value {
            Expr::FormatLit { parts, .. } => parts.clone(),
            Expr::StringLit { value, .. } => vec![FormatLitPart::Static(value.clone())],
            value => vec![FormatLitPart::Interp(Box::new(value.clone()))],
        };
        let mut left = shape.iter();
        let (mut sets, mut texts) = (Vec::new(), Vec::new());
        for piece in parts {
            let value = match piece {
                FormatLitPart::Static(text) => {
                    sets.extend(text.bytes().map(|b| vec![b]));
                    continue;
                }
                FormatLitPart::Interp(value) => Term::new(&value)?,
            };
            let wrong = || format!("{head}: nothing reads back what a hole says");
            let Call(writer, args) = &value else {
                return Err(wrong());
            };
            let [number, width] = &args[..] else {
                return Err(wrong());
            };
            let width = match width {
                Number(n) => *n,
                Call(_, args) => match args[..] {
                    [Number(n)] => n,
                    _ => return Err(wrong()),
                },
                _ => return Err(wrong()),
            };
            let writer = self
                .ops
                .iter()
                .find(|o| o.name == *writer && o.arity() == 2);
            let writer = writer.ok_or_else(wrong)?;
            let (_, reader) = self.reader(writer).ok_or_else(wrong)?;
            let digits = self.digits(writer, reader)?;
            // The bytes from the one that counts most, and nothing between.
            let number = match number {
                Call(to, of) if *to == writer.inputs[0] && of.len() == 1 => &of[0],
                number => number,
            };
            let (start, mut terms) = linear(number).ok_or_else(wrong)?;
            terms.sort_by_key(|t| std::cmp::Reverse(t.0));
            let least = terms.last().map_or(0, |t| t.0);
            let mut most = 0i64;
            let mut text = String::new();
            for (n, (times, hole)) in terms.iter().enumerate() {
                let next = left.next().map(|s| spelt(std::slice::from_ref(s)));
                let after = terms
                    .get(n + 1)
                    .map_or(Some(*times), |t| t.0.checked_mul(256));
                if start != 0
                    || least < 1
                    || next != Some(format!("`{{{hole}}}`"))
                    || after != Some(*times)
                {
                    return Err(wrong());
                }
                most = times
                    .checked_mul(255)
                    .and_then(|t| t.checked_add(most))
                    .ok_or_else(wrong)?;
                text += &format!(
                    "{{{part}Number -> Quotient({times}) -> Remainder(256) -> Byte -> String}}"
                );
            }
            let room = u32::try_from(width)
                .ok()
                .and_then(|w| digits.base.checked_pow(w));
            if room.is_none_or(|room| most >= room) {
                return Err(format!(
                    "{head}: {width} digits do not hold what a hole says"
                ));
            }
            texts.push((sets.len(), width, reader, text));
            let bytes = digits
                .runs
                .iter()
                .flat_map(|(from, to, shift)| from + shift..=to + shift);
            let mut set = bytes.map(|b| b as u8).collect::<Vec<_>>();
            set.sort();
            sets.extend((0..width).map(|_| set.clone()));
        }
        if left.next().is_some() {
            return Err(format!("{head}: {} is not written in full", quoted(shape)));
        }
        let mut body = Vec::new();
        for (n, (at, width, reader, text)) in texts.iter().enumerate() {
            let one = format!("{part}Text{}", n + 1);
            let text = text.replace(&format!("{part}Number"), &format!("{one}Number"));
            *heads += &format!(
                "{one} = String\n\n{one}Digits = {}\n\n{one}Number = Int\n\n{one}Digits => {one}Number {{ {one}Digits -> {} -> Sum(0) }}\n\n{one}Number => {one} {{ `{text}` }}\n\n",
                reader.inputs[0], reader.name
            );
            body.push(format!(
                "String -> Substring({0}At -> Sum({at}) -> From * {0}At -> Sum({1}) -> To) -> {one}Digits -> {one}Number -> {one}",
                op.name,
                *at as i64 + width - 1,
                            ));
        }
        let body = body
            .into_iter()
            .reduce(|a, b| format!("{a} -> Joined({b})"));
        *heads += &format!(
            "{part} = String\n\n{}At * String => {part} {{ {} }}\n\n",
            op.name,
            body.map_or("\"\"".into(), |body| format!("`{{{body}}}`"))
        );
        Ok((sets, part))
    }

    // `Int -> Text -> Read = Int`: the text that is read back as a number,
    // and the shortest of several. What is read is a sum of digits, each
    // times what all the values of the next ones come to, so that a digit
    // is what is left of a quotient. A last law may ask for a length.
    fn written(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let (input, width) = match &op.inputs[..] {
            [input] => (input, None),
            [input, width] => (input, Some(width)),
            _ => return Ok(None),
        };
        let (name, head) = (&op.name, &op.head);
        let whole = |ty: &String| self.root(ty) == "Int";
        if !op.inputs.iter().all(whole) || op.output != *name || self.root(name) != "String" {
            return Ok(None);
        }
        let number = Name(input.clone());
        let text = Call(name.clone(), op.inputs.iter().cloned().map(Name).collect());
        let truth = Call("True".into(), vec![]);
        let Some((law, reader)) = self.reader(op) else {
            return Ok(None);
        };
        used[law] = true;
        if let Some(width) = width {
            let length = Call("Length".into(), vec![text.clone()]);
            let said = Call("Ge".into(), vec![length, Name(width.clone())]);
            let law = self
                .laws
                .iter()
                .position(|(l, r)| *l == said && *r == truth);
            let missing = || format!("{head}: no law says what {width} does");
            used[law.ok_or_else(missing)?] = true;
        }
        // The numbers that a caller may hand.
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        for (i, (l, r)) in self.laws.iter().enumerate() {
            let Call(test, args) = l else { continue };
            match (&test[..], &args[..]) {
                ("Ge", [of, Number(n)]) if *of == number && *r == truth => low = *n,
                ("Le", [of, Number(n)]) if *of == number && *r == truth => high = *n,
                _ => continue,
            }
            used[i] = true;
        }
        let rows = self.rows(reader)?;
        if self.last(reader, &rows).is_some() {
            let digits = self.counted_digits(op, reader, width, "")?;
            let body = format!(
                "`{{0 -> Difference({input}) -> {name}Negative -> {name}Spelled{}}}`",
                digits.1
            );
            if low < 0 {
                return Err(format!("{head}: no text is read as a negative {input}"));
            }
            return Ok(Some(format!("{}{head} {{ {body} }}", digits.0)));
        }
        let mut heads = String::new();
        let mut choices = Vec::new();
        for (at, (shape, value)) in rows.iter().enumerate() {
            let wrong = || format!("{head}: cannot write {} back", quoted(shape));
            let (start, terms) = linear(value).ok_or_else(wrong)?;
            // One hole of any number of digits.
            if let [(sign @ (1 | -1), Call(of, args))] = &terms[..] {
                let of = |o: &&Operation| {
                    o.name == *of && o.inputs.len() == 1 && args[..] == [Name(o.inputs[0].clone())]
                };
                let digits = self.ops.iter().find(of).ok_or_else(wrong)?;
                if self.last(digits, &self.rows(digits)?).is_some() {
                    if start != 0 {
                        return Err(wrong());
                    }
                    let fixed = shape.len() - 1;
                    let less = match fixed {
                        0 => String::new(),
                        n => format!(" -> Difference({n})"),
                    };
                    let (found, given) = self.counted_digits(op, digits, width, &less)?;
                    if heads.is_empty() {
                        heads = found;
                    } else if heads != found {
                        return Err(wrong());
                    }
                    let below = match sign {
                        1 => format!("0 -> Difference({input})"),
                        _ => input.clone(),
                    };
                    let spelled = format!("{below} -> {name}Negative -> {name}Spelled{given}");
                    let text = self.filled(shape, |_| Some(spelled.clone()));
                    let ends = if *sign == 1 {
                        (0, i64::MAX)
                    } else {
                        (i64::MIN, 0)
                    };
                    choices.push((fixed, ends, text.ok_or_else(wrong)?));
                    continue;
                }
            }
            if width.is_some() {
                return Err(wrong());
            }
            // Each hole of one digit, from the greatest factor to the least.
            let mut digits = Vec::new();
            for (factor, term) in terms {
                let (of, reads) = match &term {
                    Call(reads, args) if args.len() == 1 => (&args[0], Some(reads)),
                    term => (term, None),
                };
                let runs = self.runs(of, reads).ok_or_else(wrong)?;
                digits.push((factor, of.clone(), runs));
            }
            digits.sort_by_key(|d| std::cmp::Reverse(d.0));
            let (mut factor, mut least) = (1, start);
            let mut holes = Vec::new();
            for (n, (times, of, runs)) in digits.iter().enumerate().rev() {
                let (from, to) = (runs[0].0, runs[runs.len() - 1].1);
                if *times != factor {
                    return Err(format!(
                        "{head}: {of} counts {times} times in {}, and {factor} would leave no gap",
                        quoted(shape)
                    ));
                }
                factor = factor.checked_mul(to - from + 1).ok_or_else(wrong)?;
                least += times * from;
                let digit = format!("{name}Digit{}At{}", at + 1, n + 1);
                let mut body = String::new();
                for (from, to, shift) in runs.iter().rev() {
                    let byte = match shift {
                        0 => format!("{digit}Worth -> Byte -> String"),
                        n => format!("{digit}Worth -> {} -> Byte -> String", moved(*n)),
                    };
                    body = match body.is_empty() {
                        true => byte,
                        false => format!(
                            "{digit}Worth -> Le({to}) -> (\n* False {{ {body} }}\n* True {{ {byte} }}\n)"
                        ),
                    };
                    let _ = from;
                }
                heads += &format!(
                    "{digit} = String\n\n{digit}Worth = Int\n\n{digit}Worth => {digit} {{ {body} }}\n\n"
                );
                holes.push((of.clone(), *times, to - from + 1, from, digit));
            }
            let most = least + (factor - 1);
            let text = self.filled(shape, |hole| {
                let (_, times, many, from, digit) = holes.iter().find(|h| h.0 == *hole)?;
                let mut value = input.clone();
                let mut step = |op: &str, n: i64, none: i64| {
                    if n != none {
                        value += &format!(" -> {op}({n})");
                    }
                };
                step("Difference", least, 0);
                step("Quotient", *times, 1);
                if times * many != factor {
                    step("Remainder", *many, 0);
                }
                step("Sum", *from, 0);
                Some(format!("{value} -> {digit}Worth -> {digit}"))
            });
            choices.push((shape.len(), (least, most), text.ok_or_else(wrong)?));
        }
        // The shorter first, and nothing left without a text.
        choices.sort_by_key(|c| c.0);
        for (at, (length, (from, to), _)) in choices.iter().enumerate() {
            let twice = choices[..at].iter().filter(|c| c.0 == *length).any(|c| {
                let shared = (c.1 .0.max(*from).max(low), c.1 .1.min(*to).min(high));
                // Without a sign or with one, 0 is the same.
                shared.0 <= shared.1 && shared != (0, 0)
            });
            if twice {
                return Err(format!("{head}: two texts of one length are read alike"));
            }
        }
        let mut left = vec![(low, high)];
        let mut body = Vec::new();
        for (_, (from, to), text) in &choices {
            let inside = left.iter().any(|(a, b)| a.max(from) <= b.min(to));
            if !inside {
                continue;
            }
            let mut tests = Vec::new();
            if left[0].0 < *from {
                tests.push(format!("{input} -> Ge({from})"));
            }
            if left[left.len() - 1].1 > *to {
                tests.push(format!("{input} -> Le({to})"));
            }
            let mut next = Vec::new();
            for (a, b) in left {
                if a < *from {
                    next.push((a, b.min(from - 1)));
                }
                if b > *to {
                    next.push((a.max(to + 1), b));
                }
            }
            left = next;
            body.push((tests, text));
            if left.is_empty() {
                break;
            }
        }
        if let Some((gap, _)) = left.first() {
            return Err(match gap {
                &i64::MIN => format!("{head}: no text is read as a negative {input}"),
                gap => format!("{head}: no text is read as {gap}"),
            });
        }
        let (_, last) = body.pop().ok_or(format!("{head}: no text to write"))?;
        let mut body = body
            .into_iter()
            .rev()
            .fold(last.clone(), |rest, (tests, text)| {
                let test = match &tests[..] {
                    [one, two] => format!("{one} -> And({two})"),
                    all => all.concat(),
                };
                format!("{test} -> (\n* False {{ {rest} }}\n* True {{ {text} }}\n)")
            });
        body = body.trim().to_string();
        Ok(Some(format!("{heads}{head} {{ {body} }}")))
    }

    // The constructor that reads back what another writes, by the law that
    // says so.
    fn reader(&self, op: &Operation) -> Option<(usize, &Operation)> {
        let value = Name(op.inputs[0].clone());
        let text = Call(
            op.name.clone(),
            op.inputs.iter().cloned().map(Name).collect(),
        );
        let back = |(l, r): &(Term, Term)| {
            let Call(read, args) = l else { return None };
            let read = |o: &&Operation| {
                let mut chain = std::iter::successors(Some(&op.name), |ty| self.types.get(*ty));
                o.name == *read && o.inputs.len() == 1 && chain.any(|ty| *ty == o.inputs[0])
            };
            let same = match r {
                Call(some, all) if some == "Ok" || some == "Some" => all[..] == [value.clone()],
                r => *r == value,
            };
            let reader = self.ops.iter().find(read);
            reader.filter(|_| same && args[..] == [text.clone()])
        };
        let mut found = self.laws.iter().enumerate();
        found.find_map(|(i, l)| Some((i, back(l)?)))
    }

    // Any number of digits: the last one is what is left of the number
    // divided by the base, and the others are written from the quotient.
    // Going by negative numbers reaches the least Int too.
    fn counted_digits(
        &self,
        op: &Operation,
        digits: &Operation,
        width: Option<&String>,
        less: &str,
    ) -> Result<(String, String), String> {
        let name = &op.name;
        let Digits { base, runs, empty } = self.digits(op, digits)?;
        let mut last = String::new();
        for (_, to, shift) in runs.iter().rev() {
            let byte = format!(
                "0 -> {} -> Difference({name}Negative -> Remainder({base})) -> Byte -> String",
                moved(*shift)
            );
            last = match last.is_empty() {
                true => byte,
                false => format!("0 -> Difference({name}Negative -> Remainder({base})) -> Le({to}) -> (\n* False {{ {last} }}\n* True {{ {byte} }}\n)"),
            };
        }
        let (more, mut test, none) = match empty {
            true => (0, format!("{name}Negative -> Eq(0)"), "\"\"".to_string()),
            false => (
                1,
                format!("{name}Negative -> Quotient({base}) -> Eq(0)"),
                format!("{name}Negative -> {name}Last"),
            ),
        };
        let (mut types, mut held, mut next, mut given) = Default::default();
        if let Some(width) = width {
            test += &format!(" -> And({name}Left -> Le({more}))");
            types = format!("{name}Left = Int\n\n");
            held = format!("{name}Left * ");
            next = format!("({name}Left -> Difference(1) -> {name}Left)");
            given = format!("({width}{less} -> {name}Left)");
        }
        Ok((
            format!(
                "{types}{name}Last = String\n\n{name}Negative = Int\n\n{name}Spelled = String\n\n\
                 {name}Negative => {name}Last {{ {last} }}\n\n\
                 {held}{name}Negative => {name}Spelled {{ {test} -> (\n* False {{ {name}Negative -> Quotient({base}) -> {name}Negative -> {name}Spelled{next} -> Joined({name}Negative -> {name}Last) }}\n* True {{ {none} }}\n) }}\n\n"
            ),
            given,
        ))
    }

    // How a text is read digit by digit.
    fn digits(&self, op: &Operation, digits: &Operation) -> Result<Digits, String> {
        let head = &op.head;
        let rows = self.rows(digits)?;
        let wrong = || format!("{head}: {} is not read digit by digit", digits.inputs[0]);
        let (digit, value) = self.last(digits, &rows).ok_or_else(wrong)?;
        // The digit alone, or as another constructor reads it.
        let worth = |t: &Term| match t {
            Call(reads, args) if args[..] == [Name(digit.into())] => Some(Some(reads.clone())),
            t => (*t == Name(digit.into())).then_some(None),
        };
        let before = Call(digits.name.clone(), vec![Name(digits.inputs[0].clone())]);
        let (start, mut terms) = linear(value).ok_or_else(wrong)?;
        terms.sort_by_key(|t| t.1 != before);
        let [(base, first), (1, one)] = &terms[..] else {
            return Err(wrong());
        };
        let reads = worth(one).filter(|_| *first == before).ok_or_else(wrong)?;
        let mut runs = self
            .runs(&Name(digit.into()), reads.as_ref())
            .ok_or_else(wrong)?;
        for run in &mut runs {
            *run = (run.0 + start, run.1 + start, run.2 - start);
        }
        if *base < 2 || runs[0].0 != 0 || runs[runs.len() - 1].1 != base - 1 {
            return Err(format!(
                "{head}: in base {base} a {digit} has to be worth 0 to {}",
                base - 1
            ));
        }
        // What the shortest text is worth.
        let alone = linear(value).map(|(n, _)| (n, vec![(1, one.clone())]));
        let mut none = None;
        for (shape, value) in &rows {
            match &shape[..] {
                [] if *value == Number(0) => none = Some(true),
                [Shape::Hole(d, None)] if d == digit && linear(value) == alone => {
                    none = none.or(Some(false));
                }
                [_, _] => {}
                _ => return Err(wrong()),
            }
        }
        let empty = none.ok_or_else(wrong)?;
        Ok(Digits {
            base: *base,
            runs,
            empty,
        })
    }

    // What the bytes of a hole are worth: runs of values that follow each
    // other, and how far the bytes are from them.
    fn runs(&self, hole: &Term, reads: Option<&String>) -> Option<Vec<(i64, i64, i64)>> {
        let ty = match hole {
            Name(ty) => ty.clone(),
            Field(of, _) => of.to_string(),
            _ => return None,
        };
        let bytes = |ty: &str| {
            let all = self.bytes(ty)?;
            let (from, to) = (i64::from(*all.first()?), i64::from(*all.last()?));
            (all.len() as i64 == to - from + 1).then_some((from, to))
        };
        let Some(reads) = reads else {
            let (from, to) = bytes(&ty)?;
            return Some(vec![(from, to, 0)]);
        };
        let reads = |o: &&Operation| o.name == *reads && o.inputs[..] == [ty.clone()];
        let rows = self.rows(self.ops.iter().find(reads)?).ok()?;
        let mut all = Vec::new();
        for (shape, value) in rows {
            let (digit, (start, terms)) = match (&shape[..], linear(&value)?) {
                ([Shape::Hole(digit, None)], value) => (digit, value),
                // A digit of its own.
                ([Shape::Byte(b)], (n, terms)) if terms.is_empty() => {
                    all.push((n, n, i64::from(*b) - n));
                    continue;
                }
                _ => return None,
            };
            if terms != [(1, Name(digit.clone()))] {
                return None;
            }
            let (from, to) = bytes(digit)?;
            all.push((from + start, to + start, -start));
        }
        all.sort();
        let follows = all.windows(2).all(|two| two[0].1 + 1 == two[1].0);
        (follows && !all.is_empty()).then_some(all)
    }

    // A text with its holes filled, as a format string.
    fn filled(&self, shape: &[Shape], hole: impl Fn(&Term) -> Option<String>) -> Option<String> {
        let mut out = String::new();
        for piece in shape {
            match piece {
                Shape::Hole(ty, number) => {
                    let of = Name(ty.clone());
                    let of = match number {
                        Some(n) => Field(Box::new(of), n.clone()),
                        None => of,
                    };
                    out += &format!("{{{}}}", hole(&of)?);
                }
                Shape::Byte(b @ (b'{' | b'}')) => out.extend([*b as char; 2]),
                Shape::Byte(b @ (b'`' | b'\\')) => out.extend(['\\', *b as char]),
                Shape::Byte(b @ b' '..=b'~') => out.push(*b as char),
                Shape::Byte(b'\n') => out += "\\n",
                Shape::Byte(b'\r') => out += "\\r",
                Shape::Byte(b'\t') => out += "\\t",
                _ => return None,
            }
        }
        Some(format!("`{out}`"))
    }

    // The digit that a text ends with, and what the text is worth.
    fn last<'a>(
        &self,
        op: &Operation,
        rows: &'a [(Vec<Shape>, Term)],
    ) -> Option<(&'a str, &'a Term)> {
        rows.iter().find_map(|(shape, value)| match &shape[..] {
            [Shape::Hole(text, None), Shape::Hole(digit, None)] if *text == op.inputs[0] => {
                Some((&digit[..], value))
            }
            _ => None,
        })
    }

    // What a constructor gives for each shape of a text.
    fn rows(&self, op: &Operation) -> Result<Vec<(Vec<Shape>, Term)>, String> {
        let mut out = Vec::new();
        for (l, r) in &self.raw {
            if let Some(text) = shape(l, &op.name) {
                let value = op.wrapped().map_or(Some(r), |some| argument(r, some));
                if let Some(value) = value {
                    // The name of what is given says nothing more.
                    let value = match Term::new(value)? {
                        Call(to, mut of)
                            if to == op.name && matches!(of[..], [Call(..) | Number(_)]) =>
                        {
                            of.remove(0)
                        }
                        value => value,
                    };
                    out.push((pieces(text, &op.head)?, value));
                }
            }
        }
        Ok(out)
    }

    // The name of what reads a text of a type, which is of this file even
    // if the type is not.
    fn read(&self, ty: &str) -> String {
        let bytes = self.texts.get(ty).is_some_and(Vec::is_empty);
        match bytes {
            true => format!("{}{ty}Read", self.ops[0].name),
            false => format!("{ty}Read"),
        }
    }

    // The bytes that pass every test of a type.
    fn bytes(&self, ty: &str) -> Option<Vec<u8>> {
        let mut tests = self.bounds.get(ty).cloned().unwrap_or_default();
        tests.extend(self.laws.iter().filter_map(|(l, r)| bound(l, r, ty)));
        let passes = |b: &u8| {
            tests.iter().all(|(test, n, said)| {
                let b = i64::from(*b);
                let holds = match &test[..] {
                    "Eq" => b == *n,
                    "Ge" => b >= *n,
                    "Gt" => b > *n,
                    "Le" => b <= *n,
                    "Lt" => b < *n,
                    _ => return false,
                };
                holds == *said
            })
        };
        let all = (0..=255).filter(passes).collect::<Vec<_>>();
        (!all.is_empty()).then_some(all)
    }

    // The least or the greatest value that obeys a law:
    // `Days -> Year -> YearStart -> Le(Days) = True()`, and no greater one,
    // `Year -> YearStart -> Le(Days) -> Not -> Or(Days -> Year -> Ge(Year))
    // = True()`. Two more laws bound the search, and `Days -> Year = …` says
    // what to give when no value obeys.
    fn extreme(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let (head, name) = (&op.head, &op.name);
        if self.root(&op.output) != "Int" || op.inputs.iter().any(|i| i.contains(['^', '<'])) {
            return Ok(None);
        }
        let sorted = |mut all: Vec<String>| {
            all.sort();
            all
        };
        let plain = |t: &Term| match t {
            Call(n, args) if n == name => {
                let all = args
                    .iter()
                    .map(|a| matches!(a, Name(_)).then(|| a.to_string()));
                all.collect::<Option<Vec<_>>>().map(sorted) == Some(sorted(op.inputs.clone()))
            }
            _ => false,
        };
        let Some(rest) = self.laws.iter().position(|(l, _)| plain(l)) else {
            return Ok(None);
        };
        let subject = emit(&self.raw[rest].0);
        let truth = Call("True".into(), vec![]);
        let call = |e: &Expr, method: &str| match e {
            Expr::MethodCall {
                receiver,
                method: m,
                args,
                ..
            } if m.name == method => Some(((**receiver).clone(), args.clone())),
            _ => None,
        };
        let (mut test, mut most) = (None, None);
        let (mut low, mut high) = (None, None);
        for (i, (l, _)) in self.raw.iter().enumerate() {
            if used[i] || self.laws[i].1 != truth {
                continue;
            }
            let bound = |test: &str| {
                let (of, args) = call(l, test)?;
                (emit(&of) == *name && args.len() == 1).then(|| emit(&args[0]))
            };
            let order = call(l, "Or").and_then(|(no, args)| {
                let (not, _) = call(&no, "Not")?;
                let way = ["Ge", "Le"].into_iter().find(|way| {
                    call(args.first().unwrap_or(l), way).is_some_and(|(of, than)| {
                        emit(&of) == subject && than.len() == 1 && emit(&than[0]) == *name
                    })
                })?;
                Some((emit(&not), way == "Ge", i))
            });
            let slot = if let Some(order) = order {
                most = Some(order);
                continue;
            } else if let Some(at) = bound("Ge") {
                low.replace((at, i)).is_some()
            } else if let Some(at) = bound("Le") {
                high.replace((at, i)).is_some()
            } else {
                let mut said = l.clone();
                put(&mut said, &subject, name);
                emit(&said) != emit(l) && test.replace((said, i)).is_some()
            };
            if slot {
                return Err(format!("{head}: {} says it a second time", emit(l)));
            }
        }
        let Some((test, at)) = test else {
            return Ok(None);
        };
        let Some((than, greatest, order)) = most else {
            return Err(format!(
                "{head}: several {name} may obey these laws, none says which"
            ));
        };
        if than != emit(&test) {
            return Err(format!("{head}: {than} is not what {name} obeys"));
        }
        let (Some((low, from)), Some((high, to))) = (low, high) else {
            return Err(format!(
                "{head}: one law has to say the least {name}, one the greatest"
            ));
        };
        for i in [rest, at, order, from, to] {
            used[i] = true;
        }
        // What only rises crosses its limit once: halve the range.
        let limits = if greatest { ["Le", "Lt"] } else { ["Ge", "Gt"] };
        let limit = limits.iter().find_map(|limit| call(&test, limit));
        let halves = limit.is_some_and(|(of, args)| {
            let still = |e: &Expr| Term::new(e).is_ok_and(|t| !t.mentions(name));
            let rises = Term::new(&of).ok().and_then(|t| self.rise(&t, name));
            args.iter().all(still) && rises.is_some_and(|r| r.0 >= 0)
        });
        let rest = emit(&self.raw[rest].1);
        let inputs = op.inputs.join(" * ");
        let past = self.compared(&test).map(|law| {
            self.asked.borrow_mut().extend([
                format!("{name}Past = Bool"),
                format!("{inputs} * {name} => {name}Past {{\n    F = {law}\n    {name} = {low}..{high}\n}}"),
            ]);
        });
        let holds = |at: &str| {
            if past.is_some() {
                return format!("{at} -> {name} -> {name}Past({inputs}) -> Not");
            }
            let mut e = test.clone();
            put(&mut e, name, at);
            emit(&e)
        };
        let end = format!("{name}{}", if greatest { "High" } else { "Low" });
        let types = ["At", "Found", "High", "Low"].map(|t| format!("{name}{t} = {name}\n\n"));
        let mut types = types.concat();
        if past.is_some() {
            types += &format!("{name}Past = Bool\n\n");
        }
        let again = |low: &str, high: &str| {
            format!("{low} -> {name}Low -> {name}Found({inputs} * {high} -> {name}High)")
        };
        let over = format!("{name}Low -> Gt({name}High)");
        if !halves {
            let (l, h) = match greatest {
                true => (format!("{name}Low"), format!("{name}High -> Difference(1)")),
                false => (format!("{name}Low -> Sum(1)"), format!("{name}High")),
            };
            return Ok(Some(format!(
                "{types}{head} {{ {} }}\n\n{inputs} * {name}High * {name}Low => {name}Found {{ {over} -> (\n* False {{ {} -> (\n* False {{ {} }}\n* True {{ {end} }}\n) }}\n* True {{ {rest} }}\n) }}",
                again(&low, &high),
                holds(&end),
                again(&l, &h)
            )));
        }
        let (step, yes, no) = match greatest {
            true => (
                format!("{name}High -> Difference({name}Low) -> Sum(1) -> Quotient(2)"),
                again(&format!("{name}At"), &format!("{name}High")),
                again(&format!("{name}Low"), &format!("{name}At -> Difference(1)")),
            ),
            false => (
                format!("{name}High -> Difference({name}Low) -> Quotient(2)"),
                again(&format!("{name}Low"), &format!("{name}At")),
                again(&format!("{name}At -> Sum(1)"), &format!("{name}High")),
            ),
        };
        Ok(Some(format!(
            r#"{types}{name}Tried = {name}

{head} {{ {} }}

{inputs} * {name}High * {name}Low => {name}Found {{ {name}Low -> Lt({name}High) -> (
* False {{ {over} -> (
* False {{ {} -> (
* False {{ {rest} }}
* True {{ {name}Low }}
) }}
* True {{ {rest} }}
) }}
* True {{ {name}Low -> Sum({step}) -> {name}At -> {name}Tried({inputs} * {name}High * {name}Low) }}
) }}

{inputs} * {name}At * {name}High * {name}Low => {name}Tried {{ {} -> (
* False {{ {no} }}
* True {{ {yes} }}
) }}"#,
            again(&low, &high),
            holds(&format!("{name}Low")),
            holds(&format!("{name}At")),
        )))
    }

    // What `P(1)` and `P(-1)` are, when laws say that `P(a + b)` is
    // `P(a) * P(b)` and `P(0)` is 1, and the laws that say so.
    #[allow(clippy::type_complexity)]
    fn power(&self, op: &Operation) -> Option<(String, Option<String>, Vec<usize>)> {
        let [of] = &op.inputs[..] else { return None };
        if self.root(of) != "Int" || op.output != op.name {
            return None;
        }
        let call = |name: &str, args: Vec<Term>| Call(name.into(), args);
        let power = |t: Term| call(&op.name, vec![t]);
        let part = |i: &str| Field(Box::new(Name(of.clone())), i.into());
        let sum = call(of, vec![call("Sum", vec![part("1"), part("2")])]);
        let both = call("Product", vec![power(part("1")), power(part("2"))]);
        let bare = |t: &Term| match t {
            Call(n, args) if *n == op.name && args.len() == 1 => args[0].clone(),
            t => t.clone(),
        };
        let find = |of: Term| self.laws.iter().position(|(l, _)| *l == power(of.clone()));
        let at = find(sum).filter(|&i| {
            let r = &self.laws[i].1;
            *r == both || *r == power(both.clone())
        })?;
        let value = |t: Term| {
            let i = find(call(of, vec![t]))?;
            match bare(&self.laws[i].1) {
                Number(n) => Some((n.to_string(), i)),
                Literal(text) => Some((text, i)),
                _ => None,
            }
        };
        let number = |s: &str| s.parse::<f64>().ok();
        let (none, zero) = value(Number(0))?;
        let (one, first) = value(Number(1))?;
        let back = value(call("Difference", vec![Number(0), Number(1)]));
        let mut used = vec![at, zero, first];
        if number(&none)? != 1.0 {
            return None;
        }
        let back = match back {
            Some((back, i)) if number(&back)? * number(&one)? == 1.0 => {
                used.push(i);
                Some(back)
            }
            Some(_) => return None,
            None => None,
        };
        Some((one, back, used))
    }

    // Half of the way twice, and one more if the way is odd.
    fn powered(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let Some((one, back, laws)) = self.power(op) else {
            return Ok(None);
        };
        let (head, name, of) = (&op.head, &op.name, &op.inputs[0]);
        let least = |l: &Term| match l {
            Call(test, args) => {
                test == "Ge" && matches!(&args[..], [Name(n), Number(0..)] if n == of)
            }
            _ => false,
        };
        match (&back, self.laws.iter().position(|(l, _)| least(l))) {
            (Some(_), _) => {}
            (None, Some(i)) => used[i] = true,
            (None, None) => return Err(format!("{head}: no law says what a negative {of} gives")),
        }
        laws.iter().for_each(|&i| used[i] = true);
        let twice = format!("{name}Half -> Product({name}Half)");
        let arm = |by: &str| format!("{{ {twice} -> Product({by}) -> {name}Whole }}");
        let odd = match &back {
            Some(back) => format!("* 1 {}\n* Int {}", arm(&one), arm(back)),
            None => format!("* Int {}", arm(&one)),
        };
        let start = if one.contains('.') { "1.0" } else { "1" };
        Ok(Some(format!(
            r#"{name}Half = {name}

{name}Whole = {name}

{head} {{ {of} -> (
* 0 {{ {start} -> {name} }}
* Int {{ {of} -> Quotient(2) -> {of} -> {name} -> {name}Half -> {name}Whole({of}) -> {name} }}
) }}

{of} * {name}Half => {name}Whole {{ {of} -> Remainder(2) -> (
* 0 {{ {twice} -> {name}Whole }}
{odd}
) }}"#
        )))
    }

    // When a law compares what lists are worth, the values may not fit an
    // Int: the operations on lists have to tell. Says that it does not hold.
    fn compared(&self, test: &Expr) -> Option<String> {
        let Call(way, sides) = Term::new(test).ok()? else {
            return None;
        };
        let [x, y] = &sides[..] else { return None };
        let sums = |v: &Operation| {
            let list = matches!(&v.inputs[..], [i] if self.root(i) == "List<Int>");
            let sides = (self.sum(x, v)?, self.sum(y, v)?);
            (list && (x.mentions(&v.name) || y.mentions(&v.name))).then_some(sides)
        };
        let (x, y) = self.ops.iter().find_map(sums)?;
        match &way[..] {
            "Le" => Some(format!("{y} < {x}")),
            "Ge" => Some(format!("{x} < {y}")),
            _ => None,
        }
    }

    // How much more it is worth, at least and at most, when `name` is one
    // more. A constructor is worth what its one law says.
    fn rise(&self, t: &Term, name: &str) -> Option<(i64, i64)> {
        if !t.mentions(name) {
            return Some((0, 0));
        }
        let Call(op, args) = t else {
            return (*t == Name(name.into())).then_some((1, 1));
        };
        let (a, b) = self.rise(&args[0], name)?;
        match (&op[..], &args[1..]) {
            ("Sum", [y]) => {
                let (c, d) = self.rise(y, name)?;
                Some((a.saturating_add(c), b.saturating_add(d)))
            }
            ("Difference", [y]) => {
                let (c, d) = self.rise(y, name)?;
                Some((a.saturating_sub(d), b.saturating_sub(c)))
            }
            ("Product", [Number(k)]) if (0..1 << 20).contains(k) => {
                Some((a.checked_mul(*k)?, b.checked_mul(*k)?))
            }
            // The same number under the name of its type.
            (_, [])
                if self.types.contains_key(op) && self.root(op) == "Int" && {
                    let takes = |o: &&Operation| o.name == *op && self.root(&o.inputs[0]) == "Int";
                    !self
                        .ops
                        .iter()
                        .filter(|o| !o.inputs.is_empty())
                        .any(|o| takes(&o))
                } =>
            {
                Some((a, b))
            }
            // A power of 1 or more; past the largest Float it stays there.
            (_, []) if self.root(op) == "Float" && a >= 0 => {
                let power = self.ops.iter().find(|o| o.name == *op)?;
                let (one, _, _) = self.power(power)?;
                let one: f64 = one.parse().ok()?;
                (one >= 1.0).then_some((0, i64::MAX))
            }
            // No list is worth less than 0.
            ("Product", [Call(value, of)]) if a >= 0 && !args[1].mentions(name) => {
                let list = |ty: &str| self.root(ty) == "List<Int>";
                let worth = |v: &Operation| v.name == *value && v.inputs.iter().all(|i| list(i));
                let whole = matches!(&of[..], [Name(n)] if list(n));
                (whole && self.ops.iter().any(worth)).then_some((0, i64::MAX))
            }
            ("Quotient", [Number(k)]) if *k > 0 && a >= 0 => Some((0, b.saturating_add(k - 1) / k)),
            _ => {
                let of = |l: &Term| match l {
                    Call(n, all) if n == op && all.len() == args.len() => {
                        let names = all.iter().map(|a| match a {
                            Name(n) => Some(n.clone()),
                            _ => None,
                        });
                        names.collect::<Option<Vec<_>>>()
                    }
                    _ => None,
                };
                let mut all = self.laws.iter().filter_map(|(l, r)| Some((of(l)?, r)));
                let ((names, body), None) = (all.next()?, all.next()) else {
                    return None;
                };
                // Only a plain value of `name` is followed inside.
                let same = |(a, n): (&Term, &String)| *a == Name(name.into()) && n == name;
                let still = |(a, _): (&Term, &String)| !a.mentions(name);
                (args.iter().zip(&names).all(|p| same(p) || still(p)))
                    .then(|| self.rise(body, name))?
            }
        }
    }

    fn module(&self, blocks: &[String]) -> Result<String, String> {
        let types = self.types.iter().map(|(n, b)| format!("{n} = {b}"));
        let spec = types
            .chain(blocks.iter().cloned())
            .collect::<Vec<_>>()
            .join("\n\n");
        if std::env::var_os("CANON_LAWS").is_some() {
            eprintln!("{spec}\n");
        }
        for name in blocks.iter().filter_map(|b| declared(b)) {
            if self.named.contains(name) {
                self.taken.borrow_mut().insert(name.to_string());
            }
        }
        // The types are here already.
        let found = synthesis::derive(&spec)?;
        let given = |b: &&str| {
            let mut types = self.types.iter();
            !types.any(|(name, body)| b.split_once(" = ") == Some((name, body)))
        };
        let found = found.trim().split("\n\n").filter(given);
        Ok(found.collect::<Vec<_>>().join("\n\n"))
    }

    // An operation on lists or numbers, by its own laws.
    fn alone(&self, op: &Operation, used: &mut [bool]) -> Result<String, String> {
        let known = |ty: &str| {
            self.generics.iter().any(|g| g == ty)
                || self.types.keys().any(|t| stem(t) == ty)
                || ["Bool", "Float", "Int", "List", "Option", "String"].contains(&ty)
        };
        if let Some(input) = op
            .inputs
            .iter()
            .find(|i| !known(stem(i).split('^').next().unwrap()))
        {
            return Err(format!(
                    "{}: a law speaks of values and {input} is not one of this file, an effect needs a body",
                    op.head
                ));
        }
        // Without a variable, only what an empty input gives is a law.
        let empty = |t: &Term| match t {
            Call(n, args) if *n == op.name => match args.first() {
                Some(Call(n, all)) => n == "List" && all.is_empty(),
                Some(Literal(text)) => text == "\"\"",
                _ => false,
            },
            _ => false,
        };
        let laws = self.laws.iter().enumerate();
        let laws = laws.filter(|(i, (l, r))| !used[*i] && (l.open() || r.open() || empty(l)));
        let mine = laws.filter(|(_, (l, _))| match l {
            Call(n, args) if *n == op.name => args.len() == op.arity(),
            Call(_, args) => args.first().is_some_and(|a| {
                matches!(a, Call(n, args) if *n == op.name && args.len() == op.arity())
                    || *a == Name(op.name.clone())
            }),
            _ => false,
        });
        let (at, mine): (Vec<_>, Vec<_>) = mine.unzip();
        at.into_iter().for_each(|i| used[i] = true);
        if mine.is_empty() {
            return Err(format!("{}: no law says what it gives", op.head));
        }
        let list = op.inputs.iter().find(|i| i.starts_with("List<"));
        if list.is_some() && op.inputs.len() == 1 && !op.ordered.is_empty() {
            return self.sorted(op, &mine);
        }
        if list.is_some_and(|_| self.root(&op.output).starts_with("List<")) {
            return self.folded(op, &mine);
        }
        if self.root(&op.output) == "Bool" && op.arity() == 2 {
            return self.located(op, &mine);
        }
        if op.inputs == ["String"] && op.output == format!("Option<{}>", op.name) {
            return self.inverted(op, &mine);
        }
        if op.inputs == ["String"] || list.is_some() && op.inputs.len() == 1 {
            return self.spelled(op, &mine);
        }
        Err(format!("{}: no solver reads these laws", op.head))
    }

    // Int => Option<Percent>, with what every Percent satisfies: `Percent ->
    // Le(100) = True()`. `Int -> Percent = … -> Err` is what the others give.
    fn bounded(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let about =
            |t: &Term| matches!(t, Call(_, args) if args.first() == Some(&Name(op.name.clone())));
        let tests = |i: &usize| !used[*i] && about(&self.laws[*i].0);
        let tests: Vec<_> = (0..used.len()).filter(tests).collect();
        let laws: Vec<_> = tests.iter().map(|i| &self.laws[*i]).collect();
        let held = match &op.inputs[..] {
            [one] if op.wrapped().is_some() && !laws.is_empty() => &one[..],
            _ => return Ok(None),
        };
        let held = match held {
            "Float" => self.measured(op, &laws)?,
            "Int" => self.refined(op, &laws)?,
            _ => return Ok(None),
        };
        let any = |e: &Expr| matches!(e, Expr::Ident(n) if n.name == op.inputs[0]);
        let of = |(l, _): &(Expr, Expr)| argument(l, &op.name).is_some_and(any);
        let others = self.raw.iter().position(of);
        tests.into_iter().chain(others).for_each(|i| used[i] = true);
        kept(op, held, others.map(|i| emit(&self.raw[i].1))).map(Some)
    }

    fn refined(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Vec<String>, String> {
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        let mut never = Vec::new();
        for (l, r) in laws {
            let about = |t: &Term| *t == Name(op.name.clone());
            if let (Call(test, args), Call(t, _)) = (l, r) {
                if let ([x, Number(n)], "Eq", "False") = (&args[..], &test[..], &t[..]) {
                    if about(x) {
                        never.push(format!("Int -> Eq({n}) -> Not"));
                        continue;
                    }
                }
            }
            let bound = match (l, r) {
                (Call(test, args), Call(t, _)) if t == "True" => match &args[..] {
                    [x, Number(n)] if about(x) => Some((&test[..], *n)),
                    _ => None,
                },
                _ => None,
            };
            match bound {
                Some(("Ge", n)) => low = low.max(n),
                Some(("Gt", n)) => {
                    low = low.max(
                        n.checked_add(1)
                            .ok_or(format!("{}: no Int satisfies {l} = {r}", op.head))?,
                    )
                }
                Some(("Le", n)) => high = high.min(n),
                Some(("Lt", n)) => {
                    high = high.min(
                        n.checked_sub(1)
                            .ok_or(format!("{}: no Int satisfies {l} = {r}", op.head))?,
                    )
                }
                _ => return Err(format!("{}: cannot use {l} = {r}", op.head)),
            }
        }
        if low > high {
            return Err(format!(
                "{}: the laws contradict each other, no {} exists",
                op.head, op.name
            ));
        }
        let tests = [("Ge", low, i64::MIN), ("Le", high, i64::MAX)];
        let tests = tests.iter().filter(|(_, n, open)| n != open);
        let tests = tests.map(|(test, n, _)| format!("Int -> {test}({n})"));
        Ok(tests.chain(never).collect())
    }

    // The same over floats. Every comparison with NaN is false, so a law
    // that must hold keeps NaN out.
    fn measured(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Vec<String>, String> {
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut tests = Vec::new();
        for (l, r) in laws {
            let wrong = || format!("{}: cannot use {l} = {r}", op.head);
            let (Call(test, args), true) = (l, *r == Call("True".into(), vec![])) else {
                return Err(wrong());
            };
            let [subject, Literal(bound)] = &args[..] else {
                return Err(wrong());
            };
            let value = bound.parse::<f64>().map_err(|_| wrong())?;
            match &test[..] {
                _ if *subject != Name(op.name.clone()) => return Err(wrong()),
                "Ge" => low = low.max(value),
                "Le" => high = high.min(value),
                _ => return Err(wrong()),
            }
            tests.push(format!("Float -> {test}({bound})"));
        }
        if low > high {
            return Err(format!(
                "{}: the laws contradict each other, no {} exists",
                op.head, op.name
            ));
        }
        Ok(tests)
    }

    // Where a text holds another: `any -> Joined(it) -> … = True()`. The
    // answer is False for a text that no choice of the others gives.
    fn located(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<String, String> {
        let [(l, r)] = laws else {
            return Err(format!("{}: one law has to say when it is True", op.head));
        };
        let wrong = || format!("{}: cannot use {l} = {r}", op.head);
        let (Call(_, args), true) = (l, *r == Call("True".into(), vec![])) else {
            return Err(wrong());
        };
        let [whole, held] = &args[..] else {
            return Err(wrong());
        };
        // The text and the one it holds, by the names of the inputs.
        let (text, part) = match &op.inputs[..] {
            [two] if self.root(two.trim_end_matches("^2")) == "String" => {
                let ty = two.trim_end_matches("^2");
                (format!("{ty}.1"), format!("{ty}.2"))
            }
            [a, b] if [a, b].iter().all(|i| self.root(i) == "String") => match held {
                Name(n) if n == a => (b.clone(), a.clone()),
                Name(n) if n == b => (a.clone(), b.clone()),
                _ => return Err(wrong()),
            },
            _ => return Err(wrong()),
        };
        fn factors<'a>(t: &'a Term, all: &mut Vec<&'a Term>) {
            match t {
                Call(n, parts) if n == "Joined" => parts.iter().for_each(|p| factors(p, all)),
                t => all.push(t),
            }
        }
        let mut all = Vec::new();
        factors(whole, &mut all);
        let known = all.iter().map(|f| *f == held).collect::<Vec<_>>();
        let free = |f: &&Term| matches!(f, Name(_) | Field(..));
        let twice = (1..all.len()).any(|i| all[..i].contains(&all[i]));
        if twice || !all.iter().all(free) {
            return Err(wrong());
        }
        let (head, name) = (&op.head, &op.name);
        let room = |from: &str| {
            format!("{text} -> Substring({from} -> From * {from} -> Sum({part} -> Length) -> Difference(1) -> To) -> Eq({part})")
        };
        let fits = |body: String| {
            format!("{head} {{ {part} -> Length -> Gt({text} -> Length) -> (\n* False {{ {body} }}\n* True {{ False() }}\n) }}")
        };
        match known[..] {
            [true, false] => Ok(fits(room("1"))),
            [false, true] => Ok(fits(room(&format!(
                "{text} -> Length -> Difference({part} -> Length) -> Sum(1)"
            )))),
            [false, true, false] => {
                let start = format!("{name}Start");
                let (step, here) = (format!("{start} -> Sum(1) -> {start}"), room(&start));
                let inputs = op.inputs.join(" * ");
                let given = |from: &str| format!("{from} -> {name}Found({text} * {part})");
                Ok(format!(
                    "{name}Found = {name}\n\n{name}Start = Int\n\n{head} {{ {first} }}\n\n{start} * {inputs} => {name}Found {{\n{start} -> Sum({part} -> Length) -> Difference(1) -> Gt({text} -> Length) -> (\n* False {{ {here} -> (\n* False {{ {next} }}\n* True {{ True() }}\n) }}\n* True {{ False() }}\n) }}",
                    first = given(&format!("{start}(1)")).replace(&format!("{start}(1) ->"), &format!("1 -> {start} ->")),
                    next = given(&step),
                ))
            }
            _ => Err(wrong()),
        }
    }

    // `X -> String -> X = Some(X)`: reading is the inverse of writing, and
    // a text nobody writes reads as None.
    fn inverted(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<String, String> {
        let (head, name) = (&op.head, &op.name);
        let me = Name(name.clone());
        let written = Call("String".into(), vec![me.clone()]);
        let [(l, r)] = laws else {
            return Err(format!("{head}: one law has to say how it is written"));
        };
        if *l != Call(name.clone(), vec![written]) || *r != Call("Some".into(), vec![me]) {
            return Err(format!("{head}: cannot use {l} = {r}"));
        }
        let ty = self
            .types
            .get(name)
            .ok_or(format!("{head}: unknown {name}"))?;
        let subject = [(name.clone(), self.variants(name))];
        let rows = self.raw.iter();
        let rows = rows.filter_map(|(l, r)| Some((row(l, r, "String", &subject)?.0.remove(0), r)));
        let rows = rows.collect::<Vec<_>>();
        // A union of tags: each text gives back the one that writes it.
        if !rows.is_empty() && rows.iter().all(|(tag, _)| tag.is_some()) {
            let mut arms = BTreeMap::new();
            for (tag, text) in &rows {
                let tag = tag.as_ref().unwrap();
                let Expr::StringLit { .. } = text else {
                    return Err(format!("{head}: {tag} is not written as a fixed text"));
                };
                if let Some(other) = arms.insert(emit(text), tag) {
                    return Err(format!(
                        "{head}: {other} and {tag} are both written {}, which one to read is not said",
                        emit(text)
                    ));
                }
            }
            let arms = arms.iter();
            let arms = arms.map(|(text, tag)| format!("* {text} {{ {tag}() -> Some }}"));
            return Ok(format!(
                "{head} {{ String -> (\n{}\n* String {{ None() }}\n) }}",
                arms.collect::<Vec<_>>().join("\n")
            ));
        }
        let [(None, Expr::FormatLit { parts, .. })] = &rows[..] else {
            return Err(format!(
                "{head}: no text with holes says how {name} is written"
            ));
        };
        let product = ty.contains(" * ");
        let (mut text, mut fields) = (Vec::new(), Vec::new());
        for part in parts {
            match part {
                FormatLitPart::Static(fixed) if fixed.is_empty() => {}
                FormatLitPart::Static(fixed) => {
                    text.extend(fixed.bytes().map(|b| b.to_string()));
                }
                FormatLitPart::Interp(hole) => {
                    let field = match Term::new(hole)? {
                        Field(of, f) if product && *of == Name(name.clone()) => f,
                        Call(to, of)
                            if !product
                                && of[..] == [Name(name.clone())]
                                && to == self.root(name) =>
                        {
                            name.clone()
                        }
                        _ => return Err(format!("{head}: nothing reads back what a hole says")),
                    };
                    let root = self.root(&field);
                    if fields.contains(&(field.clone(), root.clone())) {
                        return Err(format!("{head}: {field} is written twice"));
                    }
                    text.push(format!("[{name}{field}Read]"));
                    fields.push((field, root));
                }
            }
        }
        if fields.len() != ty.split(" * ").count() {
            return Err(format!(
                "{head}: the text does not say every part of {name}"
            ));
        }
        let mut spec = vec![
            format!("{name}Refused = String"),
            format!("{name}Read = List<{name}Texts>"),
        ];
        let texts = fields.iter().map(|(f, _)| format!("{name}{f}Text"));
        let texts = texts.collect::<Vec<_>>();
        spec.extend(texts.iter().map(|t| format!("{t} = String")));
        spec.push(format!("{name}Texts = {}", texts.join(" * ")));
        for (field, root) in &fields {
            let shape = match &root[..] {
                "Int" => "\"0\" + \"-\"? 49..57 48..57*",
                "String" => "0..255*",
                _ => return Err(format!("{head}: nothing reads a {field} back")),
            };
            spec.push(format!("{name}{field}Read = ParseStep"));
            spec.push(format!(
                "Int * String => {name}{field}Read {{\n    Prefix = {shape}\n    Failure = \"\"\n}}"
            ));
        }
        spec.push(format!(
            "String => Result<{name}Read, {name}Refused> {{\n    Whole = {}\n    Failure = \"\"\n}}",
            text.join(" ")
        ));
        let readers = synthesis::derive(&spec.join("\n\n"))
            .map_err(|e| format!("{head}: two values may be written alike ({e})"))?;
        // Built back, it has to write the same text.
        let whole = |field: &str| match product {
            true => format!("{name}Texts.{name}{field}Text"),
            false => format!("{name}Texts -> {name}{field}Text"),
        };
        let value = |(field, root): &(String, String)| match &root[..] {
            "Int" => format!("{} -> {name}{field}Value -> {field}", whole(field)),
            _ => format!("{} -> String -> {field}", whole(field)),
        };
        let values = fields.iter().map(value).collect::<Vec<_>>();
        let names = fields.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>();
        let built = match product {
            true => format!("{} -> {name}({})", fields[0].0, names[1..].join(" * ")),
            false => fields[0].0.clone(),
        };
        let given = match product {
            true => format!("{} -> {name}Built({})", values[0], values[1..].join(" * ")),
            false => format!("{} -> {name}Built", values[0]),
        };
        let body = format!("{given} -> {name}Checked(String)");
        // What is no Int is not written back as it was.
        let ints = fields.iter().filter(|(_, root)| root == "Int");
        let ints = ints.map(|(field, _)| {
            let text = format!("{name}{field}Text");
            format!("{name}{field}Value = Int\n\n{text} => {name}{field}Value {{ {text} -> String -> Int -> (\n* Err<MalformedInt> {{ 0 }}\n* Ok<Int> {{ Int }}\n) }}\n\n")
        });
        let ints = ints.collect::<String>();
        let inputs = names.join(" * ");
        let back = match product {
            true => String::new(),
            false => format!("{name} -> "),
        };
        Ok(format!(
            "{readers}\n{ints}{name}Built = {name}\n\n{name}Checked = {name}\n\n{inputs} => {name}Built {{ {built} }}\n\n{name}Built * String => Option<{name}Checked> {{ {name}Built -> {back}String -> Eq(String) -> (\n* False {{ None() }}\n* True {{ {name}Built -> {name}Checked -> Some }}\n) }}\n\n{head} {{ String -> {name}Read -> (\n* Err<{name}Refused> {{ None() }}\n* Ok<{name}Read> {{ {name}Read -> First -> (\n* None {{ None() }}\n* Some<{name}Texts> {{ {body} }}\n) }}\n) }}"
        ))
    }

    // `X -> W -> X = Some(X)`, where a text W is written by cases: what
    // each variant is written as is read back. A hole may be measured by
    // one before it, `{X -> Length}`, and then holds any text, or that many
    // values one after the other. Of a text that is only the beginning of
    // one, `X -> W -> Substring(From(1) * Int -> To) -> W -> X` may say more
    // than of the others, `W -> X`.
    fn reread(&self, op: &Operation, used: &mut [bool]) -> Result<Option<String>, String> {
        let (head, name) = (&op.head, &op.name);
        let ([writing], Some(some)) = (&op.inputs[..], op.wrapped()) else {
            return Ok(None);
        };
        let variants = self.variants(name);
        if variants.is_empty() || self.root(writing) != "String" || writing == "String" {
            return Ok(None);
        }
        let back = format!("{name} -> {writing} -> {name}");
        let whole = format!("{name} -> {some}");
        let (mut law, mut cut, mut other) = (None, None, None);
        for (at, (l, r)) in self.raw.iter().enumerate() {
            let (said, value) = (on_one_line(l), on_one_line(r));
            if said == back && value == whole {
                law = Some(at);
            } else if said
                == format!(
                    "{name} -> {writing} -> Substring(From(1) * Int -> To) -> {writing} -> {name}"
                )
            {
                cut = Some((at, r));
            } else if said == format!("{writing} -> {name}") {
                other = Some((at, emit(r)));
            }
        }
        let Some(law) = law else { return Ok(None) };
        used[law] = true;
        let wrong = |why: String| format!("{head}: {why}");
        let broken = match (&other, some) {
            (Some((at, value)), _) => {
                used[*at] = true;
                value.clone()
            }
            (None, "Some") => "None()".into(),
            _ => return Err(wrong(format!("no law speaks of any other {writing}"))),
        };
        let unfinished = match cut {
            None => broken.clone(),
            Some((at, value)) => {
                used[at] = true;
                self.beginning(value, name, writing, &whole)
                    .ok_or(wrong(format!(
                        "the beginning of a {writing} is told by its length"
                    )))?
            }
        };
        let (shapes, _) = self.shapes(&mut vec![false; used.len()])?;
        let subject = [(name.clone(), variants.clone())];
        let output = |to: &str| op.output.replacen(&name[..], to, 1);
        let (mut spec, mut heads, mut starts) = (Vec::new(), Vec::new(), Vec::new());
        let step = |to: &str, text: &str| {
            format!("Int * String => {to} {{\n    Prefix = {text}\n    End = \"unfinished\"\n    Failure = \"\"\n}}")
        };
        let bytes = |all: &[u8]| {
            let all = all.iter().map(u8::to_string);
            all.collect::<Vec<_>>().join(" ")
        };
        let mut rows = Vec::new();
        for (l, r) in &self.raw {
            if let Some((mut tags, _)) = row(l, r, writing, &subject) {
                rows.push((tags.remove(0), r));
            }
        }
        if rows.is_empty() {
            return Err(wrong(format!("no law says how a {name} is written")));
        }
        for (i, (tag, text)) in rows.iter().enumerate() {
            let tag = tag
                .as_ref()
                .ok_or(wrong(format!("{} is of no one variant", emit(text))))?;
            let row = self.measured_text(tag, text, writing, op, &shapes);
            let row = row.map_err(wrong)?;
            let fixed = |all: &[u8]| all.iter().map(|b| Shape::Byte(*b)).collect::<Vec<_>>();
            let held = row
                .held
                .iter()
                .map(|text| Shape::As(text.clone()))
                .collect();
            let start = [fixed(&row.before), held, fixed(&row.after)].concat();
            if start.is_empty() {
                return Err(wrong(format!("{tag} is written as nothing")));
            }
            let (n, next) = (i + 1, i + 2);
            spec.push(format!("{name}Start{n} = ParseStep"));
            let text = shapes.sequence(&start)?.join(" ");
            spec.push(step(&format!("{name}Start{n}"), &text));
            starts.push(start);
            let rest = match i + 1 < rows.len() {
                true => format!("Int -> {name}Try{next}(String)"),
                false => format!("Int -> {name}Missed(String)"),
            };
            heads.push(format!("{name}Try{n} = {name}Told\n\nInt * String => {} {{ Int -> {name}Start{n}(String) -> (\n* ParseFail {{ {rest} }}\n* ParsePos {{ Int -> {name}From -> {name}Got{n}(ParsePos.Int -> {name}At * String) }}\n) }}", output(&format!("{name}Try{n}"))));
            let to = |to: &str| output(&format!("{name}{to}{n}"));
            let done = |value: String, at: &str| {
                format!("{value} -> {name} -> {name}Told({at}) -> {some}")
            };
            let held = format!(
                "String -> Substring({name}From -> Sum({}) -> From * {name}At -> Difference({}) -> To)",
                row.before.len(),
                row.after.len() + 1
            );
            let number = |then: String| {
                format!("{held} -> Int -> (\n* Err<MalformedInt> {{ {broken} }}\n* Ok<Int> {{ Int -> {then} }}\n)")
            };
            let here = format!("{name}At");
            let got = match &row.kind {
                Kind::Fixed => done(format!("{tag}()"), &here),
                Kind::Number => number(done(tag.clone(), &here)),
                Kind::Text(ty) => {
                    let label = match ty == tag {
                        true => ty.clone(),
                        false => format!("{ty} -> {tag}"),
                    };
                    let made = self.ops.iter().find(|o| o.name == *ty);
                    let (no, yes) = match made.and_then(Operation::wrapped) {
                        Some("Ok") => {
                            let error = made.unwrap().output.split_once(", ");
                            let error = error.unwrap().1.trim_end_matches('>');
                            (format!("Err<{error}>"), format!("Ok<{ty}>"))
                        }
                        _ => ("None".into(), format!("Some<{ty}>")),
                    };
                    format!(
                        "{held} -> {ty} -> (\n* {no} {{ {broken} }}\n* {yes} {{ {} }}\n)",
                        done(label, &here)
                    )
                }
                Kind::Measured(_) => {
                    number(format!("{name}Size -> {name}Body{n}({name}At * String)"))
                }
            };
            heads.push(format!(
                "{name}Got{n} = {name}Told\n\n{name}From * {name}At * String => {} {{ {got} }}",
                to("Got")
            ));
            let Kind::Measured(end) = &row.kind else {
                continue;
            };
            // What follows the measured part, then the value.
            let list = self.root(tag).starts_with("List<");
            let (given, body, value) = match list {
                true => (
                    format!("{name}At * {name}Held * String"),
                    format!("{name}Held"),
                    format!("{name}Held -> {tag}"),
                ),
                false => (
                    format!("{name}At * {name}Size * String"),
                    format!("{name}Size"),
                    format!("String -> Substring({name}At -> From * {name}At -> Sum({name}Size) -> Difference(1) -> To) -> {tag}"),
                ),
            };
            let at = match list {
                true => here.clone(),
                false => format!("{name}At -> Sum({name}Size) -> {name}At"),
            };
            let after = match end.is_empty() {
                true => done(value, &at),
                false => {
                    spec.push(format!("{name}End{n} = ParseStep"));
                    spec.push(step(&format!("{name}End{n}"), &bytes(end)));
                    let to_int = match list {
                        true => format!("{name}At -> Sum(0)"),
                        false => format!("{name}At -> Sum({name}Size)"),
                    };
                    format!(
                        "{to_int} -> {name}End{n}(String) -> (\n* ParseFail {{ ParseFail.String -> {name}Why -> {name}Lost }}\n* ParsePos {{ {} }}\n)",
                        done(value, &format!("ParsePos.Int -> {name}At"))
                    )
                }
            };
            heads.push(format!(
                "{name}Closed{n} = {name}Told\n\n{given} => {} {{ {after} }}",
                to("Closed")
            ));
            let sized = format!("{name}Body{n} = {name}Told\n\n{name}At * {name}Size * String");
            heads.push(match list {
                false => format!("{sized} => {} {{ String -> Length -> Difference({name}At) -> Sum(1) -> Lt({name}Size) -> (\n* False {{ {name}At -> {name}Closed{n}({body} * String) }}\n* True {{ {unfinished} }}\n) }}", to("Body")),
                true => format!("{sized} => {} {{ {name}At -> {name}Each{n}(List() -> {name}Held * {name}Size * String) }}\n\n{name}Each{n} = {name}Told\n\n{name}At * {name}Held * {name}Size * String => {} {{ {name}Size -> Eq(0) -> (\n* False {{ {name}At -> Sum(0) -> {name}Try1(String)? -> {name}Next{n}({name}Held * {name}Size * String) }}\n* True {{ {name}At -> {name}Closed{n}({body} * String) }}\n) }}\n\n{name}Next{n} = {name}Told\n\n{name}Held * {name}Size * {name}Told * String => {} {{ {name}Told.{name}At -> {name}Each{n}({name}Held -> Append({name}Told.{name}) -> {name}Held * {name}Size -> Difference(1) -> {name}Size * String) }}", to("Body"), to("Each"), to("Next")),
            });
        }
        let any = shapes.choice(starts)?.join(" ");
        spec.push(format!("{name}Begun = ParseStep"));
        spec.push(step(&format!("{name}Begun"), &any));
        // Where one ends has to be known without what follows it.
        let mut check = spec.clone();
        check.push(format!("{name}Apart = ParseStep"));
        check.push(format!(
            "String => {name}Apart {{\n    Whole = {any} 0..255\n    Failure = \"\"\n}}"
        ));
        let module = |spec: &[String]| {
            self.module(spec)
                .map_err(|e| wrong(format!("two values may be written alike ({e})")))
        };
        module(&check)?;
        let types = [
            format!("{name}At = Int"),
            format!("{name}From = Int"),
            format!("{name}Held = List<{name}>"),
            format!("{name}Size = Int"),
            format!("{name}Told = {name} * {name}At"),
            format!("{name}Why = String"),
        ];
        heads.push(format!("{name}Lost = {name}Told\n\n{name}Why => {} {{ {name}Why -> String -> (\n* \"unfinished\" {{ {unfinished} }}\n* String {{ {broken} }}\n) }}", output(&format!("{name}Lost"))));
        heads.push(format!("{name}Missed = {name}Told\n\nInt * String => {} {{ Int -> {name}Begun(String) -> (\n* ParseFail {{ ParseFail.String -> {name}Why -> {name}Lost }}\n* ParsePos {{ {broken} }}\n) }}", output(&format!("{name}Missed"))));
        heads.push(format!("{head} {{ 1 -> {name}Try1({writing} -> String)? -> {name}Whole({writing} -> Length) }}\n\n{name}Whole = {name}\n\n{name}Told * Int => {} {{ {name}Told.{name}At -> Gt(Int) -> (\n* False {{ {broken} }}\n* True {{ {name}Told.{name} -> {some} }}\n) }}", output(&format!("{name}Whole"))));
        Ok(Some(format!(
            "{}\n\n{}\n\n{}",
            types.join("\n\n"),
            module(&spec)?,
            heads.join("\n\n")
        )))
    }

    // What a text of `Int < Length(W(X))` gives, if the whole is read when
    // it is as long.
    fn beginning(&self, value: &Expr, name: &str, writing: &str, whole: &str) -> Option<String> {
        let Expr::Match {
            scrutinee, arms, ..
        } = value
        else {
            return None;
        };
        let asked = |sign: &str| format!("Int -> {sign}({name} -> {writing} -> Length)");
        let [no, yes] = &arms[..] else { return None };
        let ([no], [yes]) = (&no.body.exprs[..], &yes.body.exprs[..]) else {
            return None;
        };
        let (all, begun) = match on_one_line(scrutinee) {
            it if it == asked("Lt") => (no, yes),
            it if it == asked("Ge") => (yes, no),
            _ => return None,
        };
        (on_one_line(all) == whole).then(|| emit(begun))
    }

    // How a variant is written: fixed bytes, then at most one part that is
    // read by itself, and what this one measures.
    fn measured_text(
        &self,
        tag: &str,
        text: &Expr,
        writing: &str,
        op: &Operation,
        shapes: &Shapes,
    ) -> Result<Written, String> {
        let digits = "(48 + 49..57 48..57*)";
        let mut row = Written {
            before: vec![],
            held: None,
            after: vec![],
            kind: Kind::Fixed,
        };
        let parts = match text {
            Expr::StringLit { value, .. } => {
                row.before.extend(value.bytes());
                return match self.root(tag) == "Unit" {
                    true => Ok(row),
                    false => Err(format!("the text does not say what {tag} holds")),
                };
            }
            Expr::FormatLit { parts, .. } => parts,
            _ => return Err(format!("{} is no text", emit(text))),
        };
        let me = Name(tag.to_string());
        let mut sized = false;
        for part in parts {
            let hole = match part {
                FormatLitPart::Static(fixed) => {
                    match (&mut row.kind, &row.held) {
                        (Kind::Measured(end), _) => end.extend(fixed.bytes()),
                        (_, None) => row.before.extend(fixed.bytes()),
                        _ => row.after.extend(fixed.bytes()),
                    }
                    continue;
                }
                FormatLitPart::Interp(hole) => Term::new(hole)?,
            };
            let root = self.root(tag);
            let itself = hole == me || hole == Call("String".into(), vec![me.clone()]);
            if hole == Call("Length".into(), vec![me.clone()]) && row.held.is_none() {
                row.held = Some(digits.into());
                sized = true;
            } else if sized && matches!(row.kind, Kind::Fixed) {
                let entries = root == format!("List<{}>", op.name);
                match &hole {
                    _ if itself && root == "String" => {
                        if self
                            .ops
                            .iter()
                            .any(|o| o.name == tag && o.wrapped().is_some())
                        {
                            return Err(format!("a {tag} is not any text"));
                        }
                    }
                    Call(each, of) if entries && of[..] == [me.clone()] => {
                        self.one_by_one(each, &op.name, writing)?;
                    }
                    _ => return Err("nothing reads back what a hole says".into()),
                }
                row.kind = Kind::Measured(vec![]);
            } else if itself && row.held.is_none() && root == "Int" {
                row.held = Some("(48 + 45? 49..57 48..57*)".into());
                row.kind = Kind::Number;
            } else if itself && row.held.is_none() && root == "String" {
                let mut ty = tag.to_string();
                while !shapes.texts.contains_key(&ty) {
                    ty = match self.types.get(&ty) {
                        Some(of) if of != "String" => of.clone(),
                        _ => return Err(format!("nothing says where the text of {tag} ends")),
                    };
                }
                row.held = Some(shapes.inlined(&ty, &mut vec![])?);
                row.kind = Kind::Text(ty);
            } else {
                return Err("nothing reads back what a hole says".into());
            }
        }
        match (&row.kind, sized) {
            (Kind::Fixed, _) => Err(format!("the text does not say what {tag} holds")),
            _ => Ok(row),
        }
    }

    // A list written as its entries, one after the other.
    fn one_by_one(&self, each: &str, name: &str, writing: &str) -> Result<(), String> {
        let of = |t: Term| Call(each.into(), vec![t]);
        let half = |i: &str| Field(Box::new(Name("List".into())), i.into());
        let one = (
            of(Call("List".into(), vec![Name(name.into())])),
            Call(writing.into(), vec![Name(name.into())]),
        );
        let joined = |a: Term, b: Term| Call("Joined".into(), vec![a, b]);
        let both = (
            of(joined(half("1"), half("2"))),
            joined(of(half("1")), of(half("2"))),
        );
        match self.laws.contains(&one) && self.laws.contains(&both) {
            true => Ok(()),
            false => Err(format!(
                "no law says that {each} is the {writing} of each {name} in turn"
            )),
        }
    }

    // The image of one byte and of a concatenation, over the bytes of a
    // text or the entries of a list. At two bytes or more both halves are shorter.
    fn spelled(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<String, String> {
        let name = &op.name;
        let entry = op.inputs[0].strip_prefix("List<");
        let entry = entry.map_or("Byte", |e| e.trim_end_matches('>'));
        let (whole, one, at) = match entry {
            "Byte" => ("String", "String", "ByteAt"),
            _ => ("List", "List", "At"),
        };
        let input = &op.inputs[0];
        let half = |n: &str| {
            Call(
                name.clone(),
                vec![Field(Box::new(Name(whole.into())), n.into())],
            )
        };
        let (mut none, mut unit, mut both) = (None, None, None);
        let (mut empty, mut by) = (None, None);
        for (l, r) in laws {
            let wrong = || format!("{}: cannot use {l} = {r}", op.head);
            let Call(_, args) = l else {
                return Err(wrong());
            };
            let (slot, image) = match &args[0] {
                nothing
                    if !r.open()
                        && (*nothing == Literal("\"\"".into())
                            || *nothing == Call("List".into(), vec![])) =>
                {
                    empty = Some((l, r));
                    (&mut none, r.to_string())
                }
                Call(n, a) if n == one && a[..] == [Name(entry.into())] => {
                    if r.mentions(name) || r.mentions(whole) || r.to_string().contains('…') {
                        return Err(wrong());
                    }
                    (&mut unit, r.to_string())
                }
                Call(n, a) if n == "Joined" && a.len() == 2 => {
                    // What wraps the joined halves, if anything does.
                    let (joined, wrap) = match r {
                        Call(w, a) if a.len() == 1 => (&a[0], Some(w)),
                        r => (r, None),
                    };
                    let Call(j, halves) = joined else {
                        return Err(wrong());
                    };
                    // However the text is cut, these give the same.
                    if ![
                        "And", "Joined", "Maximum", "Minimum", "Or", "Product", "Sum",
                    ]
                    .contains(&&j[..])
                    {
                        return Err(wrong());
                    }
                    let (from, to) = (half("1"), half("2"));
                    let numbered = |t: &Term| match t {
                        Field(_, n) => Some(half(n)),
                        _ => None,
                    };
                    let said = a.iter().map(numbered).collect::<Option<Vec<_>>>();
                    let forwards = match said {
                        Some(said) if said == [from.clone(), to.clone()] => true,
                        Some(said) if said == [to.clone(), from.clone()] => false,
                        _ => return Err(wrong()),
                    };
                    let forwards = match &halves[..] {
                        [a, b] if *a == from && *b == to => forwards,
                        [a, b] if *a == to && *b == from => !forwards,
                        _ => return Err(wrong()),
                    };
                    let first = format!(
                        "From -> {name}Span(From -> Sum(To) -> Quotient(2) -> To * {whole})"
                    );
                    let last = format!(
                        "From -> Sum(To) -> Quotient(2) -> Sum(1) -> From -> {name}Span({whole} * To)"
                    );
                    let (a, b) = if forwards {
                        (first, last)
                    } else {
                        (last, first)
                    };
                    by = wrap.is_none().then_some(&j[..]);
                    let wrap = wrap.map_or(String::new(), |w| format!(" -> {w}"));
                    (&mut both, format!("{a} -> {j}({b}){wrap}"))
                }
                _ => return Err(wrong()),
            };
            if slot.as_ref().is_some_and(|old| *old != image) {
                return Err(format!("{}: {l} = {r} contradicts another law", op.head));
            }
            *slot = Some(image);
        }
        // Joined to nothing, a text is still itself.
        if let (Some((l, r)), Some(by)) = (empty, by) {
            let mut said = r;
            while let Call(_, a) = said {
                let [inner] = &a[..] else { break };
                said = inner;
            }
            let said = said.to_string();
            let same: &[&str] = match by {
                "And" => &["True()"],
                "Joined" => &["\"\"", "List()"],
                "Or" => &["False()"],
                "Product" => &["1", "1.0"],
                "Sum" => &["0", "0.0"],
                _ => &[&said],
            };
            if !same.contains(&&said[..]) {
                return Err(format!(
                    "{}: {l} = {r} contradicts the law of a concatenation",
                    op.head
                ));
            }
        }
        let missing = |what: &str| format!("{}: no law gives the image of {what}", op.head);
        let one = unit.ok_or(missing("one byte"))?;
        let both = both.ok_or(missing("a concatenation"))?;
        let none = match (none, &self.root(&op.output)[..]) {
            (Some(none), _) => none,
            (None, "String") => "\"\"".into(),
            (None, root) if root.starts_with("List<") => "List()".into(),
            _ => return Err(missing("\"\"")),
        };
        let output = &op.output;
        Ok(format!(
            r#"{name}Span = {output}

{head} {{ {whole} -> {name}Span(From(1) * {whole} -> Length -> To) }}

From * {input} * To => {name}Span {{
    To -> Lt(From) -> (
        * False {{ From -> Eq(To) -> (
            * False {{ {both} }}
            * True {{ {whole} -> {at}(From) -> (
                * None {{ {none} }}
                * Some<{entry}> {{ {one} }}
            ) }}
        ) }}
        * True {{ {none} }}
    )
}}"#,
            head = op.head
        ))
    }

    fn sorted(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<String, String> {
        let mut lines = Vec::new();
        for (l, r) in laws {
            let subject = |t: &Term| matches!(t, Call(n, a) if *n == op.name && a.len() == 1);
            match (l, r) {
                (Call(asc, a), Call(t, _))
                    if asc == "Ascending" && t == "True" && subject(&a[0]) =>
                {
                    lines.push(format!("    {} -> Ascending = True()", op.name));
                }
                (Call(x, a), Call(y, b))
                    if x == "Ties" && y == "Ties" && subject(&a[0]) && a[1] == b[1] =>
                {
                    lines.push(format!(
                        "    (Pivot<T>) => ({} -> Ties(Pivot) = List -> Ties(Pivot))",
                        op.name
                    ));
                }
                _ => return Err(format!("{}: cannot use {l} = {r}", op.head)),
            }
        }
        synthesis::derive(&format!("{} {{\n{}\n}}", op.head, lines.join("\n")))
    }

    // The image of one entry and of a concatenation.
    fn folded(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<String, String> {
        let mut lines = Vec::new();
        for (l, r) in laws {
            let Call(_, args) = l else { continue };
            let wrong = || format!("{}: cannot use {l} = {r}", op.head);
            let line = match args.first() {
                Some(Call(n, all)) if n == "List" && all.is_empty() => {
                    // Follows from the image of a concatenation.
                    if *r != Call("List".into(), vec![]) {
                        return Err(format!(
                            "{}: {l} = {r} contradicts the law of a concatenation, whose image of an empty list is empty",
                            op.head
                        ));
                    }
                    continue;
                }
                Some(Call(n, all)) if n == "List" => {
                    format!("    F([T]) = {}", one(r, &all[0]).ok_or_else(wrong)?)
                }
                Some(Call(n, all)) if n == "Joined" => {
                    let half = |t: &Term| match t {
                        Call(n, a) if *n == op.name && a[1..] == args[1..] => {
                            let at = all.iter().position(|x| *x == a[0])?;
                            Some(["F(A)", "F(B)"][at])
                        }
                        _ => None,
                    };
                    let Call(j, parts) = r else {
                        return Err(wrong());
                    };
                    if j != "Joined" {
                        return Err(wrong());
                    }
                    let parts = parts.iter().map(half).collect::<Option<Vec<_>>>();
                    format!("    F(A ++ B) = {}", parts.ok_or_else(wrong)?.join(" ++ "))
                }
                _ => return Err(wrong()),
            };
            let lhs = line.split(" = ").next();
            if lines
                .iter()
                .any(|k: &String| k.split(" = ").next() == lhs && *k != line)
            {
                return Err(format!("{}: {l} = {r} contradicts another law", op.head));
            }
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        self.module(&[format!("{} {{\n{}\n}}", op.head, lines.join("\n"))])
    }
}

// The value itself when it passes every test.
fn kept(op: &Operation, tests: Vec<String>, others: Option<String>) -> Result<String, String> {
    let all = tests.into_iter().reduce(|a, b| format!("{a} -> And({b})"));
    let (head, input) = (&op.head, &op.inputs[0]);
    let some = op.wrapped().unwrap_or("Some");
    let none = match (others, some) {
        (Some(others), _) => others,
        (None, "Ok") => return Err(format!("{head}: no law speaks of any other {input}")),
        (None, _) => "None()".into(),
    };
    Ok(format!(
        "{head} {{\n    {} -> (\n        * False {{ {none} }}\n        * True {{ {input} -> {some} }}\n    )\n}}",
        all.ok_or("no law")?,
    ))
}

// What becomes of a list with one entry.
fn one(image: &Term, entry: &Term) -> Option<String> {
    let Name(name) = entry else { return None };
    match image {
        Call(n, all) if n == "List" && all[..] == [entry.clone()] => Some(format!("[{name}]")),
        Call(n, all) if n == "List" && all.len() == 1 => match &all[0] {
            Call(f, args) if args[..] == [entry.clone()] => Some(format!("[{name} -> {f}]")),
            _ => None,
        },
        Case(test, arms) => {
            let Call(f, args) = &**test else { return None };
            let get = |tag: &str| arms.iter().find(|(t, _)| t == tag).map(|(_, a)| a);
            let empty = *get("False")? == Call("List".into(), vec![]);
            let kept = one(get("True")?, entry)?;
            (empty && args[..] == [entry.clone()] && kept == format!("[{name}]"))
                .then(|| format!("[{name} | {name} -> {f}]"))
        }
        _ => None,
    }
}

/// What each type of a file without parameters stands for.
pub fn types_of(source: &str) -> Vec<(String, Known)> {
    let tokens = Scanner::new(source).scan_tokens();
    let module = tokens.ok().and_then(|t| Parser::new(t).parse().ok());
    let items = module.map_or(vec![], |m| m.items);
    let laws = items.iter().filter_map(|item| match item {
        Item::Function(f) => {
            let (l, r) = f.sides()?;
            Some((Term::new(l).ok()?, Term::new(r).ok()?))
        }
        _ => None,
    });
    let laws = laws.collect::<Vec<_>>();
    let raw = items.iter().filter_map(|item| match item {
        Item::Function(f) => f.sides(),
        _ => None,
    });
    let raw = raw.collect::<Vec<_>>();
    let known = |name: &str, body: &TypeExpr| Known {
        body: emit_type_expr(body),
        bounds: laws.iter().filter_map(|(l, r)| bound(l, r, name)).collect(),
        shapes: raw
            .iter()
            .filter_map(|(l, r)| shape_of(l, r, name))
            .collect(),
        holds: vec![],
    };
    let types = items.iter().filter_map(|item| match item {
        Item::TypeDef(def) if def.generic_params.is_empty() => {
            Some((def.name.name.clone(), known(&def.name.name, &def.body)))
        }
        _ => None,
    });
    let types = types.collect::<Vec<_>>();
    let within = |name: &str| {
        let own = |hole: &String| hole != name && types.iter().any(|(n, _)| n == hole);
        let named = |hole: &String| format!("{name}{hole}");
        let mut known = types.iter().find(|(n, _)| n == name).unwrap().1.clone();
        let mut asked = vec![known.shapes.clone()];
        while let Some(shapes) = asked.pop() {
            for hole in shapes.iter().flat_map(|shape| holes_of(shape)).filter(own) {
                if !known.holds.iter().any(|(n, _)| *n == named(&hole)) {
                    let (_, held) = types.iter().find(|(n, _)| *n == hole).unwrap();
                    asked.push(held.shapes.clone());
                    known.holds.push((named(&hole), held.clone()));
                }
            }
        }
        let held = known.holds.iter_mut().map(|(_, held)| &mut held.shapes);
        for piece in held.chain([&mut known.shapes]).flatten().flatten() {
            if let Shape::Hole(hole, _) = piece {
                if own(hole) {
                    *hole = named(hole);
                }
            }
        }
        known
    };
    types.iter().map(|(n, _)| (n.clone(), within(n))).collect()
}

fn emit(e: &Expr) -> String {
    crate::emit::emit_expr(e)
}

// To compare it, wherever its lines were broken.
fn on_one_line(e: &Expr) -> String {
    emit(e).split_whitespace().collect::<Vec<_>>().join(" ")
}

type Subject = (String, Vec<(String, String)>);

/// For each input the variant a law speaks of, if one, and its value.
type Row = (Vec<Option<String>>, String);

// `inputs -> Op`, where an input is any value, a variant or a variant and
// what it holds.
fn row(l: &Expr, r: &Expr, op: &str, subjects: &[Subject]) -> Option<Row> {
    let mut inputs = Vec::new();
    let args = match l {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == op => {
            inputs.push(&**receiver);
            args
        }
        Expr::Constructor { name, args, .. } if name.name == op => args,
        _ => return None,
    };
    for a in args {
        match a {
            Expr::ProductValue { fields, .. } => inputs.extend(fields),
            a => inputs.push(a),
        }
    }
    if inputs.len() != subjects.len() {
        return None;
    }
    let mut row = vec![None; subjects.len()];
    let mut taken = vec![false; subjects.len()];
    let mut value = r.clone();
    // Those that say which input they are come first.
    let vague = |e: &&Expr| matches!(e, Expr::Ident(n) if !subjects.iter().any(|s| s.0 == n.name));
    let (last, first): (Vec<&Expr>, Vec<&Expr>) = inputs.into_iter().partition(vague);
    for input in first.into_iter().chain(last) {
        let mut take = |fits: &dyn Fn(&Subject) -> bool| {
            let at = (0..subjects.len()).find(|&i| !taken[i] && fits(&subjects[i]))?;
            taken[at] = true;
            Some(at)
        };
        let variant = |tag: &str| {
            let tag = tag.to_string();
            move |s: &Subject| s.1.iter().any(|(t, _)| *t == tag)
        };
        match input {
            Expr::Ident(id) => {
                let name = &id.name;
                if take(&|s| s.0 == *name).is_some() {
                    continue;
                }
                if let Some(at) = take(&|s| s.0.split('.').next() == Some(name)) {
                    let index = subjects[at].0.split('.').nth(1)?.to_string();
                    renamed(&mut value, name, &index);
                    continue;
                }
                let at = take(&variant(name))?;
                row[at] = Some(name.clone());
            }
            Expr::FieldAccess { .. } => {
                let text = emit(input);
                take(&|s| s.0 == text)?;
            }
            // `None()`, and `Some(T)` which is written `T -> Some`.
            Expr::Constructor { name, args, .. } if args.is_empty() => {
                // `None => Decoded`, one variant by its name.
                if name.name != "List" && take(&|s| s.0 == name.name).is_some() {
                    continue;
                }
                row[take(&variant(&name.name))?] = Some(name.name.clone());
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } if args.is_empty() => {
                let at = take(&variant(&method.name))?;
                let arm = subjects[at].1.iter().find(|(t, _)| *t == method.name)?;
                let holds = arm.1.split_once('<').map(|(_, h)| stem(h));
                let holds = holds.map(|h| h.trim_end_matches('>'));
                match &**receiver {
                    Expr::Ident(id) if holds == Some(&id.name) => {}
                    _ => return None,
                }
                row[at] = Some(method.name.clone());
            }
            _ => return None,
        }
    }
    Some((row, emit(&value)))
}

// `Bool` is the one input of two that no variant names.
fn renamed(e: &mut Expr, name: &str, index: &str) {
    put(e, name, &format!("{name}.{index}"));
}

// The inputs of a call to a constructor.
fn called(e: &Expr, op: &Operation) -> Option<Vec<Expr>> {
    let (mut inputs, args) = match e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == op.name => (vec![(**receiver).clone()], args),
        Expr::Constructor { name, args, .. } if name.name == op.name => (vec![], args),
        _ => return None,
    };
    for a in args {
        match a {
            Expr::ProductValue { fields, .. } => inputs.extend(fields.iter().cloned()),
            a => inputs.push(a.clone()),
        }
    }
    (inputs.len() == op.arity()).then_some(inputs)
}

// `first -> Joined(rest -> Op)` as `Before -> Joined(first) -> After(rest)`,
// wherever the value ends. Whether there was one, or None if the rest is
// used in another way.
fn handed_on(e: &mut Expr, op: &Operation) -> Option<bool> {
    let span = e.span();
    let ident = |name: String| Ident { name, span };
    let pipe = |receiver: Expr, method: String, args: Vec<Expr>| Expr::MethodCall {
        receiver: Box::new(receiver),
        method: ident(method),
        type_args: vec![],
        args,
        piped: true,
        span,
    };
    if let Expr::Match {
        scrutinee, arms, ..
    } = e
    {
        if calls(scrutinee, op) {
            return None;
        }
        let mut again = false;
        for arm in arms {
            let [value] = &mut arm.body.exprs[..] else {
                return None;
            };
            again |= handed_on(value, op)?;
            if let TypeExpr::Named { name, .. } = &mut arm.return_ty {
                *name = format!("{}After", op.name);
            }
        }
        return Some(again);
    }
    // The name of the list is only told.
    if let Expr::MethodCall {
        receiver,
        method,
        args,
        ..
    } = e
    {
        if method.name == op.name && args.is_empty() {
            *e = (**receiver).clone();
        }
    }
    let before = Expr::Ident(ident(format!("{}Before", op.name)));
    let after = format!("{}After", op.name);
    let (first, rest) = match e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == "Joined" && args.len() == 1 => match called(&args[0], op) {
            Some(rest) => ((**receiver).clone(), Some(rest)),
            None => (e.clone(), None),
        },
        _ => (e.clone(), None),
    };
    if calls(&first, op) || rest.iter().flatten().any(|r| calls(r, op)) {
        return None;
    }
    let again = rest.is_some();
    // One more entry needs no copy of the others.
    let joined = match first {
        Expr::Constructor { name, args, .. } if name.name == "List" && args.is_empty() => before,
        Expr::Constructor { name, args, .. }
            if name.name == "List" && !matches!(args[..], [Expr::ProductValue { .. }]) =>
        {
            pipe(before, "Append".into(), args)
        }
        first => pipe(before, "Joined".into(), vec![first]),
    };
    *e = match rest {
        Some(fields) => {
            let label = pipe(joined, format!("{}Before", op.name), vec![]);
            pipe(label, after, vec![Expr::ProductValue { fields, span }])
        }
        None => pipe(joined, after, vec![]),
    };
    Some(again)
}

// What a value says of the inputs `said` names: an arm that binds one of
// them speaks of another.
fn in_scope(e: &Expr, said: &str) -> Vec<String> {
    let Expr::Match {
        scrutinee, arms, ..
    } = e
    else {
        return vec![emit(e)];
    };
    let is_bound = |arm: &&crate::ast::MatchArm| {
        let bound = arm
            .param_ty
            .simple_name()
            .filter(|_| arm.literals.is_empty());
        bound.is_some_and(|name| {
            said.split(|c: char| !c.is_alphanumeric())
                .any(|w| w == name)
        })
    };
    let bodies = arms.iter().filter(|arm| !is_bound(arm));
    let told = bodies.flat_map(|arm| &arm.body.exprs);
    let mut out: Vec<_> = told.flat_map(|e| in_scope(e, said)).collect();
    out.push(emit(scrutinee));
    out
}

// Whether a constructor is called anywhere in a value.
fn calls(e: &Expr, op: &Operation) -> bool {
    let text = emit(e);
    let word = |c: char| !(c.is_ascii_alphanumeric() || c == '.');
    text.split(word).any(|w| w == op.name)
}

// The name `to` where `from` was written, either may be a field.
fn put(e: &mut Expr, from: &str, to: &str) {
    if emit(e) == from {
        let span = e.span();
        let ident = |name: &str| Ident {
            name: name.to_string(),
            span,
        };
        *e = match to.split_once('.') {
            Some((of, field)) => Expr::FieldAccess {
                receiver: Box::new(Expr::Ident(ident(of))),
                field: ident(field),
                span,
            },
            None => Expr::Ident(ident(to)),
        };
        return;
    }
    if let Expr::FieldAccess { .. } = e {
        return;
    }
    match e {
        Expr::Constructor { args, .. } | Expr::ProductValue { fields: args, .. } => {
            args.iter_mut().for_each(|a| put(a, from, to))
        }
        Expr::MethodCall { receiver, args, .. } => {
            put(receiver, from, to);
            args.iter_mut().for_each(|a| put(a, from, to));
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => put(inner, from, to),
        Expr::Match {
            scrutinee, arms, ..
        } => {
            put(scrutinee, from, to);
            let bodies = arms.iter_mut().flat_map(|a| &mut a.body.exprs);
            bodies.for_each(|x| put(x, from, to));
        }
        e => holes(e).into_iter().for_each(|x| put(x, from, to)),
    }
}

// The types that the holes of a text stand for.
fn holes_of(text: &[Shape]) -> impl Iterator<Item = String> + '_ {
    text.iter().filter_map(|piece| match piece {
        Shape::Hole(name, _) => Some(name.clone()),
        _ => None,
    })
}

fn pieces_of(holes: &[&str]) -> Vec<Shape> {
    let hole = |ty: &&str| Shape::Hole(ty.to_string(), None);
    holes.iter().map(hole).collect()
}

// An arm that ends a body has the type the body gives.
fn elide(e: &mut Expr, ty: &str) {
    let Expr::Match { arms, .. } = e else { return };
    for arm in arms {
        if emit_type_expr(&arm.return_ty) == ty {
            arm.return_ty = crate::ast::elided_return_ty(arm.return_ty.span());
        }
        arm.body
            .exprs
            .last_mut()
            .into_iter()
            .for_each(|e| elide(e, ty));
    }
}

// One dispatch after the other, on the inputs the laws tell apart.
fn dispatched(subjects: &[Subject], rows: &[Row]) -> Result<String, String> {
    let Some(at) = (0..subjects.len()).find(|&i| rows.iter().any(|r| r.0[i].is_some())) else {
        return match rows {
            [one] => Ok(one.1.clone()),
            [one, other, ..] => Err(format!(
                "two laws hold at once, they give {} and {}",
                one.1, other.1
            )),
            [] => Err("no law says what it gives".into()),
        };
    };
    let mut arms = Vec::new();
    for (tag, arm) in &subjects[at].1 {
        let mut left = Vec::new();
        for (said, value) in rows {
            if said[at].as_ref().is_none_or(|t| t == tag) {
                let mut said = said.clone();
                said[at] = None;
                left.push((said, value.clone()));
            }
        }
        if left.is_empty() {
            return Err(format!("no law says what it gives for {tag}"));
        }
        arms.push(format!("* {arm} {{ {} }}", dispatched(subjects, &left)?));
    }
    Ok(format!("{} -> (\n{}\n)", subjects[at].0, arms.join("\n")))
}

/// The shapes of the texts of each type, the bytes of others, and what is
/// kept of a text to make a list.
// The base of a number, the values of its digits with how far the bytes are
// from them, and whether no digit at all is 0.
struct Digits {
    base: i64,
    runs: Vec<(i64, i64, i64)>,
    empty: bool,
}

// A negative number has no literal.
fn moved(by: i64) -> String {
    match by {
        0.. => format!("Sum({by})"),
        by => format!("Difference({})", -by),
    }
}

// Whether the byte at a place may be there, and what may: a place of the
// end counts from 1, and the others are in a block.
fn placed(name: &str, ty: &str, block: &[Vec<u8>], end: &[Vec<u8>]) -> (String, String) {
    let same = block.iter().all(|set| *set == block[0]);
    let mut all = Vec::new();
    for (n, set) in end.iter().enumerate() {
        all.push((format!("{name}Place -> Eq({})", n + 1), set));
    }
    for (n, set) in block.iter().enumerate().skip(1).filter(|_| !same) {
        let test = format!(
            "{name}At -> Difference(1) -> Remainder({}) -> Eq({n})",
            block.len()
        );
        all.push((test, set));
    }
    let right = |set: &[u8]| {
        let runs = synthesis::runs(set)
            .into_iter()
            .map(|(from, to)| match from == to {
                true => format!("{name}Byte -> Eq({from})"),
                false => format!("{name}Byte -> Ge({from}) -> And({name}Byte -> Le({to}))"),
            });
        let test = runs.reduce(|a, b| format!("{a} -> Or({b})"));
        format!("{} -> {ty}", test.expect("a byte"))
    };
    let wanted = |set: &[u8]| format!("`{}`", synthesis::wanted(set));
    let mut out = (right(&block[0]), wanted(&block[0]));
    for (test, set) in all.into_iter().rev() {
        let either =
            |a: &str, b: &str| format!("{test} -> (\n* False {{ {a} }}\n* True {{ {b} }}\n)");
        out = (either(&out.0, &right(set)), either(&out.1, &wanted(set)));
    }
    out
}

// The blocks of a text from one to another: both halves of them, down to
// one block.
fn halves(name: &str, length: usize, block: &str) -> String {
    format!(
        "{name}At = Int\n\n{name}From = Int\n\n{name}Span = String\n\n{name}Step = String\n\n{name}To = Int\n\n\
         {name}At * String => {name}Step {{ {block} }}\n\n\
         {name}From * String * {name}To => {name}Span {{ {name}To -> Lt({name}From) -> (\n* False {{ {name}From -> Eq({name}To) -> (\n\
         * False {{ {name}From -> {name}Span(String * {name}From -> Sum({name}To) -> Quotient(2) -> {name}To) -> Joined({name}From -> Sum({name}To) -> Quotient(2) -> Sum(1) -> {name}From -> {name}Span(String * {name}To)) }}\n\
         * True {{ {name}From -> Difference(1) -> Product({length}) -> Sum(1) -> {name}At -> {name}Step(String) }}\n) }}\n* True {{ \"\" }}\n) }}\n\n"
    )
}

// All the blocks of a text.
fn spans(name: &str, count: &str) -> String {
    format!("1 -> {name}From -> {name}Span(String * String -> Length -> {count} -> {name}To)")
}

// What a text gives block by block, and at its end.
struct Blocks<'a> {
    op: &'a Operation,
    block: (Vec<Shape>, Expr),
    ends: Vec<(Vec<Shape>, Expr)>,
}

struct Shapes<'a> {
    laws: &'a Laws,
    texts: BTreeMap<String, Vec<Vec<Shape>>>,
    bytes: BTreeMap<String, Vec<u8>>,
    lists: BTreeMap<String, Vec<(Vec<Shape>, Term)>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Byte(u8),
    // A hole, and its number if the type is written more than once.
    Hole(String, Option<String>),
    // The same once it is known how it is read.
    As(String),
}

// A sum as what is added to it, and how many times each term counts.
fn linear(t: &Term) -> Option<(i64, Vec<(i64, Term)>)> {
    let join = |(n, all): (i64, Vec<(i64, Term)>), (m, more): (i64, Vec<(i64, Term)>), by: i64| {
        let more = more.into_iter().map(|(k, t)| Some((k.checked_mul(by)?, t)));
        let mut all = all;
        for term in more {
            let (k, t) = term?;
            match all.iter_mut().find(|a| a.1 == t) {
                Some(same) => same.0 = same.0.checked_add(k)?,
                None => all.push((k, t)),
            }
        }
        Some((n.checked_add(m.checked_mul(by)?)?, all))
    };
    match t {
        Number(n) => Some((*n, vec![])),
        Call(op, args) if args.len() == 2 => match (&op[..], &args[1]) {
            ("Sum", y) => join(linear(&args[0])?, linear(y)?, 1),
            ("Difference", y) => join(linear(&args[0])?, linear(y)?, -1),
            ("Product", Number(k)) => join((0, vec![]), linear(&args[0])?, *k),
            _ => None,
        },
        t => Some((0, vec![(1, t.clone())])),
    }
}

// `text -> Op`, where the text is a literal or has holes.
fn shape<'a>(l: &'a Expr, op: &str) -> Option<&'a Expr> {
    let text = |t: &&Expr| matches!(t, Expr::FormatLit { .. } | Expr::StringLit { .. });
    argument(l, op).filter(text)
}

// What a constructor of one input is given.
fn argument<'a>(e: &'a Expr, op: &str) -> Option<&'a Expr> {
    match e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == op && args.is_empty() => Some(receiver),
        Expr::Constructor { name, args, .. } if name.name == op && args.len() == 1 => {
            Some(&args[0])
        }
        _ => None,
    }
}

// The shape that a law gives to the texts of a type: `` Line(`…`) =
// Some(`…`) ``.
fn shape_of(l: &Expr, r: &Expr, ty: &str) -> Option<Vec<Shape>> {
    let text = shape(l, ty)?;
    let said = argument(r, "Some").or(argument(r, "Ok"))?;
    (emit(said) == emit(text)).then(|| pieces(text, "").ok())?
}

fn pieces(text: &Expr, head: &str) -> Result<Vec<Shape>, String> {
    let bytes = |s: &str| s.bytes().map(Shape::Byte).collect::<Vec<_>>();
    let parts = match text {
        Expr::FormatLit { parts, .. } => parts,
        Expr::StringLit { value, .. } => return Ok(bytes(value)),
        _ => return Err(format!("{head}: {} is no text", emit(text))),
    };
    let mut out = Vec::new();
    for part in parts {
        match part {
            FormatLitPart::Static(fixed) => out.extend(bytes(fixed)),
            FormatLitPart::Interp(hole) => {
                let hole = match Term::new(hole)? {
                    Name(n) => Shape::Hole(n, None),
                    Field(of, i) if matches!(*of, Name(_)) => Shape::Hole(of.to_string(), Some(i)),
                    t => return Err(format!("{head}: {{{t}}} is not the text of a type")),
                };
                if out.contains(&hole) {
                    return Err(format!(
                        "{head}: {} is the same text twice, number them to tell them apart",
                        emit(text)
                    ));
                }
                out.push(hole);
            }
        }
    }
    Ok(out)
}

fn spelt(shape: &[Shape]) -> String {
    let one = |s: &Shape| match s {
        Shape::Byte(b) => (*b as char).to_string(),
        Shape::Hole(n, None) | Shape::As(n) => format!("{{{n}}}"),
        Shape::Hole(n, Some(i)) => format!("{{{n}.{i}}}"),
    };
    format!("`{}`", shape.iter().map(one).collect::<String>())
}

/// `shape` as the source writes it.
fn quoted(shape: &[Shape]) -> String {
    let one = |s: &Shape| match s {
        Shape::Byte(b) => (*b as char).to_string(),
        Shape::Hole(n, None) | Shape::As(n) => format!("{{{}}}", written(n)),
        Shape::Hole(n, Some(i)) => format!("{{{} {i}}}", written(n)),
    };
    format!("`\"{}\"`", shape.iter().map(one).collect::<String>())
}

impl Shapes<'_> {
    // `{Blank}{String}` and `{String}{Blank}` give what `String` gives:
    // the bytes that may go from either end.
    fn peeled(&self, op: &Operation, rows: &[(Vec<Shape>, Expr, String)]) -> Option<String> {
        let [one, two] = rows else { return None };
        let rest = Shape::Hole("String".into(), None);
        let less = |r: &Expr| argument(r, &op.name).is_some_and(|e| emit(e) == "String");
        let blank = match (&one.0[..], &two.0[..]) {
            ([a, x], [y, b]) | ([y, b], [a, x]) if a == b && *x == rest && *y == rest => a,
            _ => return None,
        };
        let Shape::Hole(blank, None) = blank else {
            return None;
        };
        let byte = |shape: &Vec<Shape>| match &shape[..] {
            [Shape::Byte(b)] => Some(b.to_string()),
            _ => None,
        };
        let all = self.texts.get(blank)?.iter().map(byte);
        let all = all.collect::<Option<Vec<_>>>()?;
        (less(&one.1) && less(&two.1)).then(|| all.join(" + "))
    }

    fn text(&self, name: &str) -> Result<String, String> {
        self.joined(name, self.texts[name].clone())
    }

    // The same without speaking of another type.
    fn inlined(&self, name: &str, within: &mut Vec<String>) -> Result<String, String> {
        let mut all = self.texts[name].clone();
        within.push(name.to_string());
        for piece in all.iter_mut().flatten() {
            let Shape::Hole(n, _) = piece else { continue };
            if n != name && self.texts.contains_key(n) {
                if within.contains(n) {
                    return Err(format!("{name}: {n} is a part of itself"));
                }
                *piece = Shape::As(format!("({})", self.inlined(n, within)?));
            }
        }
        within.pop();
        let text = self.joined(name, all)?;
        match text.contains("Read") {
            true => Err(format!("{name}: a text of it has another inside")),
            false => Ok(text),
        }
    }

    // Whether every text starts with one, be it empty.
    fn sure(&self, name: &str) -> bool {
        let mut again = false;
        let all = &self.texts[name];
        all.contains(&vec![])
            && all.iter().all(|alt| match &alt[..] {
                [] => true,
                [one, Shape::Hole(n, _)]
                    if n == name
                        && !matches!(one, Shape::Hole(n, _) if self.texts.contains_key(n)) =>
                {
                    again = true;
                    true
                }
                _ => false,
            })
            && again
    }

    // Shapes that end with their own type repeat: `P (E + Q X)` is
    // `P (Q P)* E`.
    fn joined(&self, name: &str, all: Vec<Vec<Shape>>) -> Result<String, String> {
        let common = |all: &[Vec<Shape>]| {
            let same = |i: &usize| {
                let first = all[0].get(*i);
                first.is_some() && all.iter().all(|a| self.alike(a.get(*i), first))
            };
            (0..).take_while(same).count()
        };
        let itself = |s: Option<&Shape>| matches!(s, Some(Shape::Hole(n, _)) if n == name);
        // `E + X Q` is `E Q*`.
        if all.iter().any(|a| a.len() > 1 && itself(a.first())) {
            let (again, ends): (Vec<_>, Vec<_>) = all.into_iter().partition(|a| itself(a.first()));
            let again = again.into_iter().map(|a| a[1..].to_vec()).collect();
            let round = format!("({})*", self.choice(again)?.join(" "));
            return Ok([self.choice(ends)?, vec![round]].concat().join(" "));
        }
        let mut start = common(&all);
        if all.iter().any(|a| a.len() == start && itself(a.last())) {
            start -= 1;
        }
        let first = self.sequence(&all[0][..start])?;
        let (again, ends): (Vec<_>, Vec<_>) = all
            .into_iter()
            .map(|a| a[start..].to_vec())
            .partition(|a| itself(a.last()));
        if ends.is_empty() {
            return Err(format!("{name}: no text of it ends"));
        }
        let end = self.choice(ends)?;
        if again.is_empty() {
            return Ok([first, end].concat().join(" "));
        }
        let again = again.into_iter().map(|a| a[..a.len() - 1].to_vec());
        let round = [self.choice(again.collect())?, first.clone()].concat();
        if round.is_empty() {
            return Err(format!("{name}: a law says that it is itself"));
        }
        let round = vec![format!("({})*", round.join(" "))];
        Ok([first, round, end].concat().join(" "))
    }

    // Alternatives, read from their first difference on.
    fn choice(&self, all: Vec<Vec<Shape>>) -> Result<Vec<String>, String> {
        let mut groups: Vec<Vec<Vec<Shape>>> = Vec::new();
        let mut empty = false;
        for alt in all {
            if alt.is_empty() {
                empty = true;
                continue;
            }
            let group = groups
                .iter_mut()
                .find(|g| self.alike(g[0].first(), alt.first()));
            match group {
                Some(group) => group.push(alt),
                None => groups.push(vec![alt]),
            }
        }
        let mut out = Vec::new();
        for group in groups {
            let first = self.sequence(&group[0][..1])?;
            let rest = group.into_iter().map(|a| a[1..].to_vec()).collect();
            out.push([first, self.choice(rest)?].concat().join(" "));
        }
        Ok(match (&out[..], empty) {
            ([], _) => vec![],
            ([one], false) => vec![one.clone()],
            (_, false) => vec![format!("({})", out.join(" + "))],
            (_, true) => vec![format!("({})?", out.join(" + "))],
        })
    }

    fn alike(&self, a: Option<&Shape>, b: Option<&Shape>) -> bool {
        match (a, b) {
            (Some(Shape::Hole(a, _)), Some(Shape::Hole(b, _))) => a == b,
            (a, b) => a == b,
        }
    }

    fn sequence(&self, all: &[Shape]) -> Result<Vec<String>, String> {
        let one = |s: &Shape| match s {
            Shape::Byte(b) => Ok(b.to_string()),
            Shape::As(text) => Ok(text.clone()),
            Shape::Hole(n, _) if self.texts.contains_key(n) => Ok(format!("{n}Read")),
            Shape::Hole(n, _) if n == "Byte" => Ok("0..255".into()),
            Shape::Hole(n, _) if n == "String" => Ok("StringRead".into()),
            Shape::Hole(n, _) => {
                let set = self.bytes.get(n);
                let set = set.ok_or(format!("{n}: no law says which texts it has"))?;
                let all = set.iter().map(u8::to_string).collect::<Vec<_>>();
                Ok(format!("({})", all.join(" + ")))
            }
        };
        all.iter().map(one).collect()
    }

    // The text of a list, with what is kept between brackets.
    fn list(&self, name: &str) -> Result<String, String> {
        let mut all = Vec::new();
        for (text, value) in &self.lists[name] {
            let wrong = |why: &str| format!("{name}: {value} {why}");
            let mut kept = Vec::new();
            self.kept(value, &mut kept)
                .ok_or(wrong("is no list of texts"))?;
            let mut kept = kept.into_iter().peekable();
            let mut said = Vec::new();
            for piece in text {
                match kept.next_if(|(hole, _)| hole == piece) {
                    Some((Shape::Hole(n, i), Some(list))) if list == name => {
                        let last = std::ptr::eq(piece, &text[text.len() - 1]);
                        if !last || n == name {
                            return Err(wrong("comes back before the end"));
                        }
                        said.push(Shape::Hole(name.into(), i));
                    }
                    Some((_, Some(list))) => {
                        said.push(Shape::As(format!("({})", self.list(&list)?)))
                    }
                    Some((Shape::Hole(n, _), None)) if self.texts.contains_key(&n) => {
                        said.push(Shape::As(format!("[{n}Read]")))
                    }
                    Some(_) => return Err(wrong("keeps what is no text")),
                    None => said.push(piece.clone()),
                }
            }
            if kept.next().is_some() {
                return Err(wrong("does not follow the order of the text"));
            }
            all.push(said);
        }
        self.joined(name, all)
    }

    // The holes a list is made of, in order, with the list each gives.
    fn kept(&self, t: &Term, out: &mut Vec<(Shape, Option<String>)>) -> Option<()> {
        let hole = |t: &Term| match t {
            Name(n) => Some(Shape::Hole(n.clone(), None)),
            Field(of, i) => Some(Shape::Hole(of.to_string(), Some(i.clone()))),
            _ => None,
        };
        match t {
            Call(list, args) if list == "List" => {
                for arg in args {
                    let fields = match arg {
                        // An entry of several fields.
                        Call(n, args) if self.laws.types.get(n)?.contains(" * ") => &args[..],
                        one => std::slice::from_ref(one),
                    };
                    for mut field in fields {
                        while let Call(to, of) = field {
                            let label = self.laws.root(to) == "String" && of.len() == 1;
                            field = label.then(|| &of[0])?;
                        }
                        out.push((hole(field)?, None));
                    }
                }
                Some(())
            }
            Call(op, args) if op == "Joined" && args.len() == 2 => {
                self.kept(&args[0], out)?;
                self.kept(&args[1], out)
            }
            Call(list, args)
                if self.lists.contains_key(list) && matches!(args[..], [Name(_) | Field(..)]) =>
            {
                out.push((hole(&args[0])?, Some(list.clone())));
                Some(())
            }
            // Another name of the same list.
            Call(to, args) if args.len() == 1 && self.laws.root(to).starts_with("List<") => {
                self.kept(&args[0], out)
            }
            _ => None,
        }
    }
}

/// How a variant is written: `before`, a part read by itself, `after`.
struct Written {
    before: Vec<u8>,
    held: Option<String>,
    after: Vec<u8>,
    kind: Kind,
}

/// What the part read by itself is.
enum Kind {
    Fixed,
    Number,
    // A text of this type.
    Text(String),
    // The length of what comes next, and the bytes that end it.
    Measured(Vec<u8>),
}

/// A recursive type whose laws are stated on the list of its entries.
struct View<'a> {
    laws: &'a Laws,
    view: &'a Operation,
    carrier: &'a str,
    entry: Vec<String>,
    sorted: bool,
    distinct: bool,
}

/// What is known of the entry an operation asks about.
#[derive(Clone, Copy)]
struct Seen {
    ordered: bool,
    hit: bool,
}

impl View<'_> {
    fn solve(&mut self, used: &mut [bool], done: &mut [bool]) -> Result<String, String> {
        let (types, laws) = (&self.laws.types, &self.laws.laws);
        let carrier = stem(self.carrier).to_string();
        let sum = types[self.carrier].clone();
        let mut view = Vec::new();
        let mut keys = (None, false);
        let mut gaps = BTreeMap::new();
        let mut blocks: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for variant in sum.split(" + ") {
            let tag = stem(variant);
            let lhs = |t: &Term| {
                *t == Call(self.view.name.clone(), vec![Name(tag.into())])
                    || *t == Call(self.view.name.clone(), vec![Call(tag.into(), vec![])])
            };
            let at = laws.iter().position(|(l, _)| lhs(l));
            let at = at.ok_or(format!("no law gives the {} of {tag}", self.view.name))?;
            used[at] = true;
            let Value::List(word) = self.eval(&laws[at].1, None)? else {
                return Err(format!("{} is not a sequence", laws[at].1));
            };
            if let Some(Piece::One(parts)) = word.iter().find(|p| matches!(p, Piece::One(_))) {
                self.entry = parts.clone();
            }
            view.push(format!("    {tag} = {}", spell(&word)));
        }
        for (i, (l, r)) in laws.iter().enumerate() {
            if used[i] {
                continue;
            }
            let truth = *r == Call("True".into(), vec![]);
            match l {
                Call(name, args) if truth && (name == "Ascending" || name == "Distinct") => {
                    let field = match self.eval(&args[0], None)? {
                        Value::List(all) => match &all[..] {
                            [Piece::Many(f)] if f != &carrier => f.clone(),
                            _ => self.entry[0].clone(),
                        },
                        _ => return Err(format!("cannot use {l} = {r}")),
                    };
                    if name == "Ascending" {
                        keys.0 = Some(field);
                    } else {
                        keys.1 = true;
                    }
                    used[i] = true;
                }
                // Sizes at most `n` apart, said once from each side.
                Call(le, args) if truth && le == "Le" => {
                    let wrong = || format!("cannot use {l} = {r}");
                    let [Call(_, small), Call(sum, tall)] = &args[..] else {
                        return Err(wrong());
                    };
                    let (Some(Field(_, a)), true) = (small.first(), sum == "Sum") else {
                        return Err(wrong());
                    };
                    let [Call(_, big), Number(n)] = &tall[..] else {
                        return Err(wrong());
                    };
                    let Some(Field(_, b)) = big.first() else {
                        return Err(wrong());
                    };
                    gaps.insert((a.clone(), b.clone()), *n);
                    used[i] = true;
                }
                _ => {}
            }
        }
        match keys {
            (Some(field), true) => {
                self.sorted = true;
                view.push(format!("    Ascending = {field}"));
            }
            (None, false) => {}
            (None, true) => self.distinct = true,
            (Some(_), false) => {
                return Err(format!(
                    "{carrier}: nothing says whether a key may appear twice, add Distinct"
                ));
            }
        }
        for ((a, b), gap) in &gaps {
            if gaps.get(&(b.clone(), a.clone())) != Some(gap) {
                return Err(format!("{carrier}: nothing bounds {b} by {a} the same way"));
            }
        }
        if let Some(gap) = gaps.values().next() {
            if *gap < 1 {
                return Err(format!(
                    "{carrier}: only collections of some sizes are that balanced, allow a gap of 1"
                ));
            }
            view.push(format!("    MaxGap = {gap}"));
        }
        for (i, (l, r)) in laws.iter().enumerate() {
            if used[i] {
                continue;
            }
            // What another constructor of the file says of other types.
            let others = self.laws.ops.iter().filter(|o| {
                let about = |ty: &String| ty == self.carrier || self.same(stem(ty));
                !o.inputs.iter().any(about) && !about(&o.output)
            });
            let (left, right) = &self.laws.raw[i];
            let mut others =
                others.filter(|o| row(left, right, &o.name, &self.laws.subjects(o)).is_some());
            if others.next().is_some() {
                continue;
            }
            let Some((at, lines)) = self.read(l, r).map_err(|e| format!("{l} = {r}: {e}"))? else {
                continue;
            };
            used[i] = true;
            let known = blocks.entry(at).or_default();
            for line in lines {
                let lhs = line.split(" = ").next();
                match known.iter().find(|k| k.split(" = ").next() == lhs) {
                    Some(old) if *old != line => {
                        return Err(format!(
                            "{}: two laws contradict each other: {} and {}",
                            self.laws.ops[at].head,
                            old.trim(),
                            line.trim()
                        ));
                    }
                    Some(_) => {}
                    None => known.push(line),
                }
            }
        }
        let me = self
            .laws
            .ops
            .iter()
            .position(|o| std::ptr::eq(o, self.view))
            .unwrap();
        let entry = self.entry.join(" * ");
        let whole = vec![
            "    F(A ++ B) = F(A) ++ F(B)".to_string(),
            format!("    F([{entry}]) = [{entry}]"),
        ];
        blocks.insert(me, whole);
        let mut spec = vec![format!("{} {{\n{}\n}}", self.carrier, view.join("\n"))];
        for (at, op) in self.laws.ops.iter().enumerate() {
            let about = |ty: &String| ty == self.carrier || self.same(stem(ty));
            if !op.inputs.iter().any(about) && !about(&op.output) {
                continue;
            }
            let Some(lines) = blocks.get(&at) else {
                return Err(format!("{}: no law says what it gives", op.head));
            };
            done[at] = true;
            spec.push(format!("{} {{\n{}\n}}", op.head, lines.join("\n")));
        }
        self.laws.module(&spec)
    }

    // The operation a law defines, and what it says case by case.
    fn read(&self, l: &Term, r: &Term) -> Result<Option<(usize, Vec<String>)>, String> {
        let ops = &self.laws.ops;
        let inner = match l {
            Call(view, args) if *view == self.view.name && args.len() == 1 => &args[0],
            l => l,
        };
        let Call(name, args) = inner else {
            return Ok(None);
        };
        let carrier = stem(self.carrier);
        if name == carrier && args.is_empty() {
            let at = ops
                .iter()
                .position(|o| o.inputs.is_empty() && o.output == self.carrier);
            let at = at.ok_or(format!("nothing builds {name}()"))?;
            let Value::List(word) = self.eval(r, None)? else {
                return Err("expected a sequence".into());
            };
            return Ok(Some((at, vec![format!("    F = {}", spell(&word))])));
        }
        let Some(at) = ops.iter().position(|o| o.name == *name) else {
            return Ok(None);
        };
        let op = &ops[at];
        let sum = &self.laws.types[self.carrier];
        let tag = match args.first() {
            Some(Name(v)) => sum.split(" + ").map(stem).find(|t| t == v),
            Some(Call(v, a)) if a.is_empty() => sum.split(" + ").map(stem).find(|t| t == v),
            _ => None,
        };
        if let Some(tag) = tag {
            return Ok(Some((
                at,
                vec![format!("    F({tag}) = {}", self.size(r, op)?)],
            )));
        }
        let input = |a: &Term| op.inputs.iter().any(|i| *a == Name(stem(i).into()));
        if args.first() != Some(&Name(carrier.into())) && !args.iter().all(input) {
            return Err(format!("a law about {name} starts from {carrier}"));
        }
        if let [_, key] = &args[..] {
            if !op.inputs.iter().any(|i| stem(i) == key.to_string()) {
                return Err(format!("{key} is not an input of {name}"));
            }
        }
        let asks = self.asks(r);
        if !asks {
            let line = match self.eval(r, None)? {
                Value::List(all) => match &all[..] {
                    [Piece::Many(f)] if f != carrier => {
                        return Ok(Some((
                            at,
                            vec![
                                "    F(A ++ B) = F(A) ++ F(B)".into(),
                                format!("    F([{}]) = [{f}]", self.entry.join(" * ")),
                            ],
                        )));
                    }
                    all if self.sorted && all.len() > 1 => {
                        return Err("the result may be out of order or hold a key twice".into());
                    }
                    all => format!("    F = {}", spell(all)),
                },
                Value::Length(all) if all == [Piece::Many(carrier.into())] => {
                    return Ok(Some((
                        at,
                        vec![
                            "    F(A ++ B) = F(A) + F(B)".into(),
                            format!("    F([{}]) = 1", self.entry.join(" * ")),
                        ],
                    )));
                }
                _ => return Err("nothing here depends on the entries".into()),
            };
            return Ok(Some((at, vec![line])));
        }
        let ordered = !op.ordered.is_empty();
        let mut lines = Vec::new();
        for hit in [false, true] {
            let value = self.eval(r, Some(Seen { ordered, hit }))?;
            let image = match value {
                Value::List(all) => spell(&all),
                Value::Flag(true) => "True()".into(),
                Value::Flag(false) => "False()".into(),
                Value::Maybe(None) => "None()".into(),
                Value::Maybe(Some(s)) => format!("Some({s})"),
                Value::Length(_) => return Err("a length is not expected here".into()),
            };
            let word = self.word(Some(Seen { ordered, hit }));
            lines.push(format!("    F({}) = {image}", spell(&word)));
        }
        Ok(Some((at, lines)))
    }

    // A size from those of the children.
    fn size(&self, t: &Term, op: &Operation) -> Result<String, String> {
        Ok(match t {
            Number(n) => n.to_string(),
            Call(n, a) if *n == op.name => match &a[0] {
                Field(_, child) => format!("F({child})"),
                _ => return Err(format!("{t} is not the size of a child")),
            },
            Call(n, a) if (n == "Maximum" || n == "Sum") && a.len() == 2 => {
                format!(
                    "{} -> {n}({})",
                    self.size(&a[0], op)?,
                    self.size(&a[1], op)?
                )
            }
            _ => return Err(format!("{t} is not a size")),
        })
    }

    // Whether a result depends on where a key is found.
    fn asks(&self, t: &Term) -> bool {
        ["Contains", "Filter"].iter().any(|n| t.mentions(n))
    }

    fn word(&self, seen: Option<Seen>) -> Vec<Piece> {
        let many = |s: &str| Piece::Many(s.into());
        let equal = Piece::One(vec!["Equal".into()]);
        match seen {
            None => vec![many(stem(self.carrier))],
            Some(Seen { ordered, hit }) => {
                let (a, b) = if ordered {
                    ("Less", "Greater")
                } else {
                    ("A", "B")
                };
                match (hit, ordered) {
                    (true, _) => vec![many(a), equal, many(b)],
                    (false, true) => vec![many(a), many(b)],
                    (false, false) => vec![many(a)],
                }
            }
        }
    }

    fn entry(&self, t: &Term) -> Result<Vec<String>, String> {
        Ok(match t {
            Name(n) => vec![n.clone()],
            Field(_, part) => vec![part.clone()],
            // Every part of one value is that value.
            Call(_, args) if self.whole(args).is_some() => self.whole(args).into_iter().collect(),
            Call(_, args) => {
                let parts = args
                    .iter()
                    .map(|a| self.entry(a))
                    .collect::<Result<Vec<_>, _>>()?;
                parts.concat()
            }
            _ => return Err(format!("{t} is not an entry")),
        })
    }

    // The value whose parts these are, all of them and in order.
    fn whole(&self, parts: &[Term]) -> Option<String> {
        let Field(of, _) = parts.first()? else {
            return None;
        };
        let Name(whole) = &**of else { return None };
        // A variant is taken apart by its own law.
        let entry = |t: &str| stem(t) == whole;
        if self.laws.types[self.carrier].split(" + ").any(entry) {
            return None;
        }
        let (_, body) = self.laws.types.iter().find(|(n, _)| entry(n))?;
        let named = |f| Field(Box::new(Name(whole.clone())), stem(f).to_string());
        (body.split(" * ").map(named).collect::<Vec<_>>() == parts).then(|| whole.clone())
    }

    fn same(&self, name: &str) -> bool {
        let mut name = name;
        while let Some((_, body)) = self.laws.types.iter().find(|(n, _)| stem(n) == name) {
            if body == self.carrier {
                return true;
            }
            name = stem(body);
        }
        false
    }

    // The value of an expression on the sequence of entries.
    fn eval(&self, t: &Term, seen: Option<Seen>) -> Result<Value, String> {
        let list = |t: &Term| match self.eval(t, seen)? {
            Value::List(all) => Ok(all),
            _ => Err(format!("{t} is not a sequence")),
        };
        let equal = Piece::One(vec!["Equal".into()]);
        let unknown = || format!("nothing says what {t} is in terms of the entries");
        Ok(match t {
            Call(n, a) if *n == self.view.name && a.len() == 1 => match &a[0] {
                Name(c) if c == stem(self.carrier) => Value::List(self.word(seen)),
                // Another name of the same type.
                Name(c) if self.same(c) => Value::List(vec![Piece::Many(c.clone())]),
                Field(_, child) => Value::List(vec![Piece::Many(child.clone())]),
                _ => return Err(unknown()),
            },
            Call(n, a) if n == "Joined" && a.len() == 2 => {
                Value::List([list(&a[0])?, list(&a[1])?].concat())
            }
            Call(n, a) if n == "Append" && a.len() == 2 => {
                let entry = Piece::One(self.entry(&a[1])?);
                Value::List([list(&a[0])?, vec![entry]].concat())
            }
            Call(n, a) if n == "List" && a.is_empty() => Value::List(vec![]),
            Call(n, a) if n == "List" && a.len() == 1 => {
                Value::List(vec![Piece::One(self.entry(&a[0])?)])
            }
            // A field of every entry.
            Call(n, a) if n == "List" && a.len() == 2 => {
                let Lambda(names, body) = &a[1] else {
                    return Err(unknown());
                };
                let Field(of, field) = &**body else {
                    return Err(unknown());
                };
                if **of != Name(names[0].clone()) {
                    return Err(unknown());
                }
                let all = list(&a[0])?;
                let image = |p: &Piece| match p {
                    Piece::Many(c) if c == stem(self.carrier) => Piece::Many(field.clone()),
                    Piece::Many(c) => Piece::Many(c.clone()),
                    Piece::One(e) => Piece::One(vec![format!("{}.{field}", e[0])]),
                };
                Value::List(all.iter().map(image).collect())
            }
            Call(n, a) if n == "Contains" && a.len() == 2 => match self.eval(&a[0], seen) {
                Ok(Value::List(all)) => Value::Flag(
                    seen.is_some()
                        && all.iter().any(|p| match p {
                            Piece::One(e) => e[0].split('.').next() == Some("Equal"),
                            _ => false,
                        }),
                ),
                _ if a[0] == Name(stem(self.carrier).into()) => {
                    Value::Flag(seen.is_some_and(|s| s.hit))
                }
                _ => return Err(unknown()),
            },
            Call(n, a) if n == "Filter" && a.len() == 2 => {
                let Lambda(_, test) = &a[1] else {
                    return Err(unknown());
                };
                let Call(test, _) = &**test else {
                    return Err(unknown());
                };
                if test == "Ne" && !self.sorted && !self.distinct {
                    return Err(format!(
                        "{} may hold an entry several times, add Distinct",
                        stem(self.carrier)
                    ));
                }
                if matches!(&test[..], "Gt" | "Lt") && !seen.is_some_and(|s| s.ordered) {
                    return Err("nothing orders the keys, ask for Ord".into());
                }
                let side = |name: &str| Piece::Many(name.into());
                let all = list(&a[0])?.into_iter();
                Value::List(match &test[..] {
                    "Eq" => all.filter(|p| *p == equal).collect(),
                    "Ne" => all.filter(|p| *p != equal).collect(),
                    "Gt" => all.filter(|p| *p == side("Greater")).collect(),
                    "Lt" => all.filter(|p| *p == side("Less")).collect(),
                    _ => return Err(unknown()),
                })
            }
            Call(n, a) if n == "At" && a.len() == 2 && a[1] == Number(1) => match &list(&a[0])?[..]
            {
                [] => Value::Maybe(None),
                [Piece::One(e), ..] => Value::Maybe(Some(e[0].clone())),
                _ => return Err(unknown()),
            },
            Call(n, a) if n == "Length" && a.len() == 1 => Value::Length(list(&a[0])?),
            Call(n, a) if a.is_empty() && (n == "True" || n == "False") => Value::Flag(n == "True"),
            Case(on, arms) => {
                let Value::Flag(b) = self.eval(on, seen)? else {
                    return Err(unknown());
                };
                let tag = if b { "True" } else { "False" };
                let arm = arms.iter().find(|(t, _)| t == tag).ok_or_else(unknown)?;
                self.eval(&arm.1, seen)?
            }
            // Another constructor stands for its own law.
            Call(n, a) => {
                let call = |l: &Term| match l {
                    Call(m, b) => m == n && b.first() == a.first() && b.len() == a.len(),
                    _ => false,
                };
                let law = self.laws.laws.iter().find(|(l, _)| call(l) && a.len() == 1);
                let (_, body) = law.ok_or_else(unknown)?;
                self.eval(body, seen)?
            }
            _ => return Err(unknown()),
        })
    }
}

fn spell(word: &[Piece]) -> String {
    let one = |p: &Piece| match p {
        Piece::Many(n) => n.clone(),
        Piece::One(parts) => format!("[{}]", parts.join(" * ")),
    };
    match word {
        [] => "[]".into(),
        all => all.iter().map(one).collect::<Vec<_>>().join(" ++ "),
    }
}
