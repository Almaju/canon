//! Constructors without a body, defined by the equations of
//! their file. A free type name in an equation stands for any value. The
//! equations are read as statements about sequences and handed to the
//! solver, which returns what the source could have said itself.
use crate::ast::{
    any_within, inputs, within, Block, Expr, FunctionDef, GenericParam, Item, LitPart, Module,
    Param, TypeDef, TypeExpr,
};
use crate::made::{
    arm, arm_at, arm_of, bodied, hole, int, lambda, make, named, of, parts, passage, phrase, raw,
    said, text, ty, var,
};
use crate::packed::NOWHERE;
use crate::settled::settled;
use crate::syntax::{spans::bare, written};
use crate::synthesis::{
    self,
    grammar::{self, any, either, fixed, Kept, Rule, Said, Text as Form, Way},
    held, lists,
    number::{self, Poly},
    stem,
    view::{self, Factor, Fold, Measure, Part, Rhs},
    words, Defs,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Name(String),
    Field(Box<Term>, String),
    Call(String, Vec<Term>),
    Number(i64),
    // A text, or a number with a fraction.
    Literal(Expr),
    Lambda(Vec<String>, Box<Term>),
    Case(Box<Term>, Vec<(String, Term)>),
    // What no solver takes apart, as written.
    Other(Expr),
}
use Term::*;

/// Every expression a call is given.
fn flat(args: &[Expr]) -> impl Iterator<Item = &Expr> {
    args.iter().flat_map(|a| match a {
        Expr::ProductValue { fields, .. } => &fields[..],
        a => std::slice::from_ref(a),
    })
}

impl Term {
    fn new(e: &Expr) -> Result<Self, String> {
        let all = |args: &[Expr]| flat(args).map(Term::new).collect::<Result<Vec<_>, _>>();
        Ok(match e {
            Expr::Ident(name) => Name(name.name.clone()),
            Expr::IntLit { value, .. } => Number(*value),
            Expr::FloatLit { .. } | Expr::StringLit { .. } => Literal(e.clone()),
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
                let names = params.iter().map(|p| stem(&p.ty).into());
                Lambda(names.collect(), Box::new(only(&body.exprs)?))
            }
            Expr::Match {
                scrutinee, arms, ..
            } if arms
                .iter()
                .all(|a| a.literals.is_empty() && a.body.exprs.len() == 1) =>
            {
                let arm = |a: &crate::ast::MatchArm| {
                    Ok((stem(&a.param_ty).to_string(), only(&a.body.exprs)?))
                };
                let arms = arms.iter().map(arm).collect::<Result<_, String>>()?;
                Case(Box::new(Term::new(scrutinee)?), arms)
            }
            e => Other(e.clone()),
        })
    }

    /// The expression it was read from.
    fn expr(&self) -> Expr {
        match self {
            Name(n) => var(n),
            Field(t, n) => t.expr().part(n),
            Number(n) => int(*n),
            Literal(e) | Other(e) => e.clone(),
            Call(n, args) => match &args[..] {
                [] => make(n, []),
                [first, rest @ ..] => first.expr().with(n, rest.iter().map(Term::expr)),
            },
            Lambda(names, body) => {
                let inputs = names.iter().map(|n| ty(n)).collect();
                lambda(inputs, crate::ast::elided_return_ty(NOWHERE), body.expr())
            }
            Case(on, arms) => {
                let arms = arms.iter().map(|(tag, body)| arm(ty(tag), body.expr()));
                on.expr().told(arms.collect())
            }
        }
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
            Other(_) => true,
        }
    }

    fn mentions(&self, name: &str) -> bool {
        match self {
            Name(n) => n == name,
            Field(t, _) => t.mentions(name),
            Call(n, args) => n == name || args.iter().any(|a| a.mentions(name)),
            Number(_) | Literal(_) => false,
            Lambda(_, t) => t.mentions(name),
            Other(e) => says(e, name),
            Case(t, arms) => t.mentions(name) || arms.iter().any(|(_, a)| a.mentions(name)),
        }
    }
}

/// As a message quotes it.
impl std::fmt::Display for Term {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |all: &[Term]| {
            all.iter()
                .map(Term::to_string)
                .collect::<Vec<_>>()
                .join(" & ")
        };
        match self {
            Name(n) => write!(f, "{n}"),
            Field(t, n) => match n.parse::<u64>() {
                Ok(_) => write!(f, "{t} {n}"),
                Err(_) => write!(f, "{n}({t})"),
            },
            Number(n) => write!(f, "{n}"),
            Literal(Expr::StringLit { value, .. }) => write!(f, "{value:?}"),
            Literal(Expr::FloatLit { value, .. }) => write!(f, "{value:?}"),
            Call(n, args) => write!(f, "{n}({})", list(args)),
            Literal(_) | Other(_) | Lambda(..) | Case(..) => write!(f, "…"),
        }
    }
}

fn only(exprs: &[Expr]) -> Result<Term, String> {
    match exprs {
        [one] => Term::new(one),
        _ => Err("expected one expression".into()),
    }
}

/// Whether `e` has a name anywhere.
fn says(e: &Expr, name: &str) -> bool {
    any_within(e, &mut |e| match e {
        Expr::Ident(id) => id.name == name,
        Expr::Constructor { name: made, .. } => made.name == name,
        Expr::MethodCall { method, .. } => method.name == name,
        _ => false,
    })
}

/// `name(…)`.
fn call(name: &str, args: impl Into<Vec<Term>>) -> Term {
    Call(name.into(), args.into())
}

fn name(name: &str) -> Term {
    Name(name.into())
}

fn is_true(t: &Term) -> bool {
    *t == call("True", [])
}

struct Operation {
    head: FunctionDef,
    // What a refusal calls it.
    label: String,
    // Each value on its own.
    inputs: Vec<TypeExpr>,
    // The name it is called by, and what it returns.
    name: String,
    output: TypeExpr,
    ordered: Vec<String>,
}

type Bodies = Vec<Item>;

struct Laws {
    types: Defs,
    generics: Vec<String>,
    ops: Vec<Operation>,
    laws: Vec<(Term, Term)>,
    raw: Vec<(Expr, Expr)>,
    // What a refusal calls each.
    labels: Vec<String>,
    // What other files say of the numbers of their types.
    bounds: BTreeMap<String, Vec<Bound>>,
    texts: BTreeMap<String, Vec<Vec<Shape>>>,
    // What a search for a value needs of the lists of digits.
    asked: RefCell<Vec<number::Spec>>,
}

// The bodies found, without the types that none of the others needs.
fn needed(mut found: Bodies) -> Bodies {
    let made = |item: &Item| match item {
        Item::TypeDef(def) => def.name.name.clone(),
        Item::Function(f) => f.name.name.clone(),
    };
    let types = found.iter().filter(|b| matches!(b, Item::TypeDef(_)));
    let mut unasked: BTreeSet<_> = types.map(made).collect();
    loop {
        let mut words = BTreeSet::new();
        for item in &found {
            if !unasked.contains(&made(item)) {
                words.extend(names_of(item));
            }
        }
        let before = unasked.len();
        unasked.retain(|ty| !words.contains(ty));
        if unasked.len() == before {
            found.retain(|item| !unasked.contains(&made(item)));
            return found;
        }
    }
}

fn names_of(item: &Item) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    crate::ast::each_name(&mut item.clone(), &mut |name, _| {
        out.insert(name.clone());
    });
    out
}

/// The types of a file that were found from its laws.
pub fn names_found(given: &Module, found: &Module) -> Vec<String> {
    let declared = |module: &Module| {
        let names = module.items.iter().filter_map(|item| match item {
            Item::TypeDef(def) => Some(def.name.name.clone()),
            Item::Function(_) => None,
        });
        names.collect::<BTreeSet<_>>()
    };
    let given = declared(given);
    declared(found).difference(&given).cloned().collect()
}

// `Digit -> Ge(48) = True()`.
type Bound = (String, i64, bool);

/// A type of another file, the laws that bound its numbers and the shapes
/// of its texts.
#[derive(Clone)]
pub struct Known {
    def: TypeDef,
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
pub fn state(module: &mut Module, written: &Module) {
    let mut ordered = BTreeMap::new();
    // The types a bound is known to hold for, when the file says which.
    let mut known = BTreeMap::new();
    let mut given = Vec::new();
    let mut fields = Vec::new();
    for item in &written.items {
        let params = match item {
            Item::Function(f) => {
                let is_one = f.generic_params.is_empty();
                for p in &f.params {
                    match &p.ty {
                        TypeExpr::Product { fields, .. } => {
                            given.extend(fields.iter().map(|ty| (is_one, ty.clone())))
                        }
                        ty => given.push((is_one, ty.clone())),
                    }
                }
                &f.generic_params
            }
            Item::TypeDef(def) => {
                if let TypeExpr::Product { fields: all, .. } = &def.body {
                    fields.extend(all.iter().map(|f| (&def.name.name[..], stem(f))));
                }
                &def.generic_params
            }
        };
        for p in params {
            *ordered.entry(p.name.name.clone()).or_insert(false) |= p.bound.is_some();
            let Some(bound) = p.bound.as_ref().map(stem) else {
                continue;
            };
            let types = written.items.iter().filter_map(|item| match item {
                Item::Function(f) if f.name.name == bound && f.generic_params.is_empty() => {
                    inputs(f).into_iter().next()
                }
                _ => None,
            });
            let types = types.collect::<Vec<_>>();
            if !types.is_empty() {
                known.insert(p.name.name.clone(), types);
            }
        }
    }
    let functions = written.items.iter().filter_map(|item| match item {
        Item::Function(f) if f.sides().is_none() => Some(Operation::new(f, 0)),
        _ => None,
    });
    let functions = functions.collect::<Vec<_>>();
    // A text of the shape a law gives is a value of the type it reads.
    let texts = functions.iter().filter(|op| op.inputs.len() == 1);
    let read = |law: &Expr| {
        let mut reads = texts.clone().filter(|op| shape(law, &op.name).is_some());
        let op = reads.next()?;
        let input = stem(&op.inputs[0]);
        let other = input != "String" && reads.next().is_none();
        other.then(|| (shape(law, &op.name).unwrap().clone(), input.to_string()))
    };
    let mut laws = Vec::new();
    for item in &written.items {
        let Item::Function(law) = item else { continue };
        let Some((left, right)) = law.sides() else {
            continue;
        };
        // What a `?` lets out is given by the constructor the law defines.
        let made = match left {
            Expr::MethodCall { method, .. } => &method.name,
            Expr::Constructor { name, .. } => &name.name,
            _ => "",
        };
        let climbs = any_within(right, &mut |e| matches!(e, Expr::Try { .. }));
        let made = functions.iter().find(|op| climbs && op.name == made);
        let return_ty = made.map_or(&law.return_ty, |op| &op.output).clone();
        let mut sides = vec![left.clone(), right.clone()];
        let mut free = BTreeMap::new();
        for side in &mut sides {
            variables(side, &fields, &mut vec![], &mut free);
        }
        if let Some((text, input)) = read(left) {
            put(&mut sides[0], &text, &var(&input));
            free.entry(input).or_insert((true, 0));
        }
        // Without a variable, it may be a test: those stay.
        let law_itself = bare(item);
        if free.is_empty() && module.items.iter().any(|i| bare(i) == law_itself) {
            continue;
        }
        let params = free.iter().map(|(name, (whole, repeated))| {
            // Any `Agenda<S, T>`, before an `Agenda<Int, Int>`.
            let input = given.iter().filter(|(_, ty)| stem(ty) == name);
            let input = input.min_by_key(|(is_one, _)| *is_one);
            let ty = Box::new(input.map_or(ty(name), |(_, ty)| ty.clone()));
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
            let generic_params = generic_params.map(|((name, _), at)| {
                let known = known.get(&name[..]);
                let bound = known.map(|types| types[turn % types.len()].clone());
                crate::syntax::core::letter(name, bound.or(Some(ty(at))), law.span)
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
        Item::Function(f) => Some(f.span.piece),
        _ => None,
    });
    let texts = texts.collect::<Vec<_>>();
    // Refused laws leave the file as written: its equations are here.
    module.items.retain(|item| match item {
        Item::Function(f) if f.sides().is_some() => !texts.contains(&f.span.piece),
        _ => true,
    });
    module.items.extend(laws);
}

// The names an expression leaves free, and how many of each it speaks
// of (`List.1`, `List.2`). `Node -> Height` over a field reads it.
fn variables(
    e: &mut Expr,
    fields: &[(&str, &str)],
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
            if fields.contains(&(&of.name, &method.name)) {
                *e = Expr::FieldAccess {
                    receiver: receiver.clone(),
                    field: method.clone(),
                    span: *span,
                };
            }
        }
    }
    let names = |ty: &TypeExpr| {
        let all = match ty {
            TypeExpr::Product { fields, .. } => &fields[..],
            ty => std::slice::from_ref(ty),
        };
        // An arm binds what its variant holds.
        let all = all.iter().chain(held(&all[0]));
        all.map(|n| stem(n).to_string()).collect::<Vec<_>>()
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
        e => within(e)
            .into_iter()
            .for_each(|x| variables(x, fields, bound, free)),
    }
}

/// Why no body follows from a law, and where: the law that `refusal`
/// names, or the constructor it is about.
fn reported(refusal: String, items: &[Item]) -> (String, crate::error::Span) {
    let mut message = refusal;
    let mut span = crate::error::Span::default();
    for (at, item) in items.iter().enumerate() {
        let label = label(at);
        if message.contains(&label) {
            message = message.replace(&format!("{label}: "), "");
            message = message.replace(&label, "this law");
            match item {
                // The law says more than the constructor does.
                Item::Function(f) if span.line == 0 || f.sides().is_some() => span = f.span,
                Item::TypeDef(def) if span.line == 0 => span = def.span,
                _ => {}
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

// What a refusal calls the declaration at a place of the file.
fn label(at: usize) -> String {
    format!("§{at}§")
}

/// The module with every body found, or none if it has no law to solve.
/// `outside` is the body of a type declared elsewhere. A refusal points at
/// the arrow or the law it names.
pub fn expand(
    module: &Module,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> crate::error::Result<Option<Module>> {
    let module = settled(module.clone());
    solved(&module, outside).map_err(|refusal| {
        let (message, span) = reported(refusal, &module.items);
        crate::error::CanonError::CheckError { message, span }
    })
}

/// A declaration, and its place in the file.
type Placed = (usize, Item);

fn solved(
    module: &Module,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> Result<Option<Module>, String> {
    let mut items: Vec<Placed> = module.items.iter().map(bare).enumerate().collect();
    let imports = module.imports.iter().map(|i| i.name.name.clone());
    let mut named: BTreeSet<String> = imports.collect();
    for item in &module.items {
        named.extend(names_of(item));
        let (Item::TypeDef(TypeDef { generic_params, .. })
        | Item::Function(FunctionDef { generic_params, .. })) = item;
        named.extend(generic_params.iter().map(|p| p.name.name.clone()));
    }
    let finished = |mut found: Module| {
        crate::syntax::spans::placed(&mut found.items, &module.items);
        Some(settled(found))
    };
    let module_of = |items| Module {
        items,
        ..module.clone()
    };
    let taken = loop {
        match bodies(&items, &named, outside) {
            Ok(Ok(None)) => return Ok(None),
            Ok(Ok(Some(found))) => return Ok(finished(module_of(found))),
            Ok(Err(taken)) => break taken,
            Err(refusal) if !computed(&mut items, &refusal) => return Err(refusal),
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
    for (_, item) in &mut items {
        crate::ast::rename_item(item, &aside);
    }
    let away = named.iter().map(|n| aside.get(n).unwrap_or(n).clone());
    let known = |name: &str| outside(given.get(name).map_or(name, |n| n));
    let back = |error: String| {
        let whole = |text: String, (a, b): (&String, &String)| text.replace(a, b);
        given.iter().fold(error, whole)
    };
    let found = bodies(&items, &away.collect(), &known).map_err(back)?;
    let Ok(Some(mut found)) = found else {
        let taken = taken.into_iter().collect::<Vec<_>>().join(", ");
        return Err(format!("the bodies found need the name {taken}"));
    };
    let found_names = taken.iter().map(|n| (n.clone(), fresh(n, "Found")));
    let names: HashMap<_, _> = given.clone().into_iter().chain(found_names).collect();
    for item in &mut found {
        crate::ast::rename_item(item, &names);
    }
    Ok(finished(module_of(found)))
}

/// Whether one law alone speaks of the constructor that `refusal` is about,
/// and says what it gives for any input: that is its body then.
fn computed(items: &mut Vec<Placed>, refusal: &str) -> bool {
    let ops = items.iter().filter_map(|(at, item)| match item {
        Item::Function(f) if is_bare(f) => Some(Operation::new(f, *at)),
        _ => None,
    });
    let found = { ops }.find_map(|op| {
        let mine = items.iter().filter_map(|(law, item)| {
            let Item::Function(f) = item else { return None };
            let (left, right) = f.sides()?;
            let speaks = says(left, &op.name) || says(right, &op.name);
            speaks.then_some((*law, left, right))
        });
        let mine: Vec<_> = mine.collect();
        let [(law, left, right)] = &mine[..] else {
            return None;
        };
        let is_any = called(left, &op)? == op.subjects();
        let is_refused = refusal.starts_with(&label(*law)) || refusal.starts_with(&op.label);
        let is_itself = any_within(right, &mut |e| e == *left);
        (is_any && is_refused && !is_itself).then(|| (op.label, *law, (*right).clone()))
    });
    let Some((op, law, body)) = found else {
        return false;
    };
    items.retain(|(at, _)| *at != law);
    for (at, item) in items {
        if let (Item::Function(f), true) = (item, label(*at) == op) {
            f.body.exprs = vec![body.clone()];
        }
    }
    true
}

/// Whether a constructor has no body: its laws define it.
fn is_bare(f: &FunctionDef) -> bool {
    f.body.exprs.is_empty() && f.extern_wasm.is_none()
}

// The file with the bodies its laws ask for, or the names that they take
// from it.
fn bodies(
    items: &[Placed],
    named: &BTreeSet<String>,
    outside: &dyn Fn(&str) -> Option<Known>,
) -> Result<Result<Option<Bodies>, BTreeSet<String>>, String> {
    let asks = |item: &Item| matches!(item, Item::Function(f) if is_bare(f));
    if !items.iter().any(|(_, item)| asks(item)) {
        return Ok(Ok(None));
    }
    let mut all = Laws {
        types: BTreeMap::new(),
        generics: vec![],
        ops: vec![],
        laws: vec![],
        raw: vec![],
        labels: vec![],
        bounds: BTreeMap::new(),
        texts: BTreeMap::new(),
        asked: RefCell::default(),
    };
    let mut equations = Vec::new();
    let mut out = Vec::new();
    for (at, item) in items {
        match item {
            Item::TypeDef(def) => {
                all.types.insert(def.name.name.clone(), def.clone());
                out.push(item.clone());
            }
            Item::Function(f) => match f.sides() {
                Some((left, right)) => {
                    all.laws.push((Term::new(left)?, Term::new(right)?));
                    all.raw.push((left.clone(), right.clone()));
                    all.labels.push(label(*at));
                    equations.push(item);
                }
                None if is_bare(f) => {
                    all.ops.push(Operation::new(f, *at));
                    let letters = f.generic_params.iter().map(|p| p.name.name.clone());
                    all.generics.extend(letters);
                }
                None => out.push(item.clone()),
            },
        }
    }
    // A constructor may join the family of a type of the prelude.
    let mut asked: Vec<String> = Vec::new();
    for ty in (all.ops.iter()).flat_map(|op| op.inputs.iter().chain([&op.output])) {
        asked.extend(crate::ast::names_in_type(ty));
    }
    for def in all.types.values() {
        asked.extend(crate::ast::names_in_type(&def.body));
    }
    // And so may what a hole stands for.
    for (l, _) in &all.raw {
        let text = match l {
            Expr::MethodCall { receiver, .. } => receiver,
            Expr::Constructor { args, .. } if args.len() == 1 => &args[0],
            _ => continue,
        };
        if let Expr::FormatLit { .. } = text {
            asked.extend(holes_of(&pieces(text, "").unwrap_or_default()));
        }
    }
    let mut elsewhere = BTreeSet::new();
    while let Some(name) = asked.pop() {
        if all.types.contains_key(&name) {
            continue;
        }
        let Some(mut known) = outside(&name) else {
            continue;
        };
        let mut holds = std::mem::take(&mut known.holds);
        if let Some((taken, _)) = holds.iter().find(|(n, _)| named.contains(n)) {
            return Err(format!("{name}: its texts need the name {taken}"));
        }
        holds.push((name, known));
        for (name, known) in holds {
            asked.extend(crate::ast::names_in_type(&known.def.body));
            asked.extend(known.shapes.iter().flat_map(|shape| holes_of(shape)));
            all.bounds.insert(name.clone(), known.bounds);
            all.texts.insert(name.clone(), known.shapes);
            all.types.insert(name.clone(), known.def);
            elsewhere.insert(name);
        }
    }
    let alias = |name: &&str| match all.body(name)? {
        body @ TypeExpr::Named { .. } => Some(stem(body)),
        _ => None,
    };
    let mut names = all.types.keys();
    if let Some(name) = names.find(|name| {
        let behind = std::iter::successors(alias(&&name[..]), alias);
        behind.take(all.types.len()).any(|n| n == *name)
    }) {
        let is_it = |item: &Item| matches!(item, Item::TypeDef(def) if def.name.name == *name);
        let mine = items.iter().find(|(_, item)| is_it(item));
        let label = mine.map_or(String::new(), |(at, _)| format!("{}: ", label(*at)));
        return Err(format!("{label}{name} is defined through itself"));
    }
    let (found, tests) = all.solve()?;
    out.extend(tests.into_iter().map(|i| equations[i].clone()));
    let mut fresh: Bodies = Vec::new();
    for item in found {
        if !fresh.contains(&item) {
            fresh.push(item);
        }
    }
    let fresh = needed(fresh);
    let taken = fresh.iter().filter_map(|item| match item {
        Item::TypeDef(def) if named.contains(&def.name.name) => Some(def.name.name.clone()),
        _ => None,
    });
    let taken = taken.collect::<BTreeSet<_>>();
    if !taken.is_empty() {
        return Ok(Err(taken));
    }
    out.extend(fresh);
    Ok(Ok(Some(out)))
}

impl Operation {
    fn new(f: &FunctionDef, at: usize) -> Self {
        let inputs = inputs(f);
        let output = f.return_ty.clone();
        let peeled = match (stem(&output), held(&output)) {
            ("Option" | "Result", [of, ..]) => of,
            _ => &output,
        };
        // `Password * Session => Result<Session, Refused>` is a command too.
        let once = |i: &TypeExpr| inputs.iter().filter(|j| *j == i).count() == 1;
        let same = |i: &TypeExpr| (*i == output || i == peeled) && once(i);
        let message = inputs.iter().find(|i| inputs.iter().any(same) && !same(i));
        let ordered = f.generic_params.iter().filter(|p| p.bound.is_some());
        Operation {
            name: stem(message.unwrap_or(peeled)).to_string(),
            label: label(at),
            ordered: ordered.map(|p| p.name.name.clone()).collect(),
            head: f.clone(),
            inputs,
            output,
        }
    }

    // What the output wraps its type in, if it may be missing.
    fn wrapped(&self) -> Option<&'static str> {
        match (stem(&self.output), held(&self.output)) {
            ("Option", [of]) if *of == ty(&self.name) => Some("Some"),
            ("Result", [of, _]) if *of == ty(&self.name) => Some("Ok"),
            _ => None,
        }
    }

    // What a refusal says.
    fn error(&self) -> Option<&str> {
        match (self.wrapped()?, held(&self.output)) {
            ("Ok", [_, error]) => Some(stem(error)),
            _ => None,
        }
    }

    fn body(&self, body: Expr) -> Item {
        bodied(&self.head, body)
    }

    // The letters of the header that `ty` speaks of.
    fn letters(&self, ty: &TypeExpr) -> Vec<GenericParam> {
        let names = crate::ast::names_in_type(ty);
        let mine = self.head.generic_params.iter();
        let mine = mine.filter(|p| names.contains(&p.name.name));
        mine.map(|p| GenericParam {
            bound: None,
            ..p.clone()
        })
        .collect()
    }

    // The types of what the laws tell apart by a number, `T 1` and `T 2`.
    fn asides<'a>(
        &'a self,
        subjects: &'a [Subject],
        rows: &'a [Row],
    ) -> impl Iterator<Item = Item> + 'a {
        let cases = subjects.iter().enumerate();
        let cases = cases.flat_map(|(at, (_, cases))| cases.iter().map(move |case| (at, case)));
        cases.filter_map(|(at, case)| {
            let name = aside(case, at);
            let is_read = |row: &Row| any_within(&row.1, &mut |e| *e == var(&name));
            let holds = held(case).first().filter(|_| rows.iter().any(is_read))?;
            let mut def = named(&name, holds.clone());
            if let Item::TypeDef(def) = &mut def {
                def.generic_params = self.letters(holds);
            }
            Some(def)
        })
    }

    // The passage from another input to the same answer.
    fn takes(&self, name: &str) -> bool {
        self.inputs == [ty(name)]
    }

    // The inputs as a law names them.
    fn subjects(&self) -> Vec<Expr> {
        let same = |i: &TypeExpr| self.inputs.iter().filter(|j| *j == i).count();
        let mut seen = Vec::new();
        let each = self.inputs.iter().map(|input| {
            seen.push(input);
            let nth = seen.iter().filter(|i| **i == input).count();
            match same(input) {
                1 => var(stem(input)),
                _ => var(stem(input)).part(&nth.to_string()),
            }
        });
        each.collect()
    }
}

impl Laws {
    // What a refusal calls the law with these sides.
    fn law(&self, l: &Term, r: &Term) -> &str {
        let at = self.laws.iter().position(|law| law.0 == *l && law.1 == *r);
        at.map_or("", |at| &self.labels[at])
    }

    fn body(&self, name: &str) -> Option<&TypeExpr> {
        self.types.get(name).map(|def| &def.body)
    }

    // The cases of a choice.
    fn cases(&self, name: &str) -> Option<&[TypeExpr]> {
        match self.body(name)? {
            TypeExpr::Union { variants, .. } => Some(variants),
            _ => None,
        }
    }

    // The parts of a product.
    fn fields(&self, name: &str) -> Option<&[TypeExpr]> {
        match self.body(name)? {
            TypeExpr::Product { fields, .. } => Some(fields),
            _ => None,
        }
    }

    // The type an alias finally stands for.
    fn root<'a>(&'a self, ty: &'a TypeExpr) -> &'a TypeExpr {
        let mut ty = ty;
        loop {
            match self.body(stem(ty)) {
                Some(body @ (TypeExpr::Named { .. } | TypeExpr::Function { .. })) => ty = body,
                _ => return ty,
            }
        }
    }

    // The name of the type that `name` stands for.
    fn kind<'a>(&'a self, name: &'a str) -> &'a str {
        let body = self.body(name).map(|body| match body {
            TypeExpr::Named { .. } => stem(self.root(body)),
            _ => name,
        });
        body.unwrap_or(name)
    }

    fn solve(&self) -> Result<(Bodies, Vec<usize>), String> {
        let mut out = Vec::new();
        let mut used = vec![false; self.laws.len()];
        let mut done = vec![false; self.ops.len()];
        for (i, op) in self.ops.iter().enumerate() {
            if let Some(found) = self.extreme(op, &mut used)? {
                out.extend(found);
                done[i] = true;
            }
        }
        for op in &self.ops {
            if let Some(found) = self.valued(op, &mut used, &mut done)? {
                out.extend(found);
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.powered(op, &mut used)? {
                    out.extend(found);
                    done[i] = true;
                }
            }
        }
        let mut blocks: Vec<Blocks> = Vec::new();
        for (i, op) in self.ops.iter().enumerate() {
            if let Some(found) = self.blocks(op, &mut used)? {
                out.extend(self.forwards(&found));
                blocks.push(found);
                done[i] = true;
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.unblocked(op, &blocks, &mut used)? {
                    out.extend(found);
                    done[i] = true;
                }
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.reread(op, &mut used)? {
                    out.extend(found);
                    done[i] = true;
                }
            }
        }
        out.extend(self.shaped(&mut used, &mut done)?);
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                if let Some(found) = self.written(op, &mut used)? {
                    out.extend(found);
                    done[i] = true;
                }
            }
        }
        for op in &self.ops {
            let [carrier] = &op.inputs[..] else { continue };
            let Some(cases) = self.cases(stem(carrier)) else {
                continue;
            };
            if stem(self.root(&op.output)) != "List" {
                continue;
            }
            let defines = |(l, _): &(Term, Term)| match l {
                Call(name, args) if *name == op.name => match &args[..] {
                    [Name(v)] => cases.iter().any(|t| stem(t) == v),
                    [Call(v, args)] if args.is_empty() => cases.iter().any(|t| stem(t) == v),
                    _ => false,
                },
                _ => false,
            };
            if self.laws.iter().any(defines) {
                let mut view = View {
                    laws: self,
                    view: op,
                    carrier: stem(carrier),
                    entry: vec![],
                    sorted: false,
                    distinct: false,
                };
                out.extend(view.solve(&mut used, &mut done)?);
            }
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
                    out.extend(found);
                    done[i] = true;
                }
            }
        }
        for (i, op) in self.ops.iter().enumerate() {
            if !done[i] {
                out.extend(self.alone(op, &mut used)?);
            }
        }
        // An equation between values is an ordinary test.
        let rest = (0..used.len()).filter(|&i| !used[i]).collect::<Vec<_>>();
        for &i in &rest {
            let (l, r) = &self.laws[i];
            if l.open() || r.open() {
                return Err(format!("no passage follows from {}", self.labels[i]));
            }
        }
        Ok((out, rest))
    }

    // The inputs as a law names them, with the variants of each.
    fn subjects(&self, op: &Operation) -> Vec<Subject> {
        let inputs = op.subjects().into_iter().zip(&op.inputs);
        inputs.map(|(e, ty)| (e, self.variants(ty))).collect()
    }

    // What laws `inputs -> Op = value` spell, one for each way the inputs
    // can be. None if they say it by other means.
    fn defined(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Bodies>, String> {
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
            let (value, mark) = (marked(r, l), marked(l, l));
            let again = any_within(&value, &mut |e| *e == mark);
            // A hole is converted by the same constructor.
            let itself = op.name == "String"
                && matches!(r, Expr::FormatLit { parts, .. } if parts.iter().any(|p| {
                    matches!(p, LitPart::Interp(e) if *l == (**e).clone().to("String"))
                }));
            if itself || again {
                return Err(format!("{}: {} says nothing", op.label, self.labels[at]));
            }
            used[at] = true;
            rows.push(row);
            told.push((l, r));
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let one = |rows: &[Row]| {
            let body = dispatched(op, &subjects, rows);
            body.map_err(|e| format!("{}: {e}", op.label))
        };
        let body = one(&rows)?;
        let Some(values) = self.gathered(op, told.iter().map(|(_, r)| *r)) else {
            let asides = op.asides(&subjects, &rows);
            return Ok(Some(asides.chain([op.body(body)]).collect()));
        };
        let rows = told.iter().zip(&values);
        let rows = rows.filter_map(|((l, _), r)| row(l, r, &op.name, &subjects));
        let body = one(&rows.collect::<Vec<_>>())?;
        // The same lists by other names, before the rest and after it.
        let list = |end: &str| {
            let name = format!("{}{end}", op.name);
            let mut def = named(&name, self.root(&op.output).clone());
            if let Item::TypeDef(def) = &mut def {
                def.generic_params = op.letters(&op.output);
            }
            (of(&name, held(&op.output).to_vec()), def)
        };
        let ((before, before_is), (after, after_is)) = (list("Before"), list("After"));
        let handed = subjects.into_iter().map(|(e, _)| e);
        let start = make("List", []).to(stem(&before));
        let start = start.with(stem(&after), handed).to(&op.name);
        let inputs = together(&op.inputs).into_iter().chain([before]).collect();
        let loops = FunctionDef {
            name: crate::syntax::core::ident(stem(&after), NOWHERE),
            params: crate::syntax::core::params(inputs, NOWHERE),
            return_ty: after,
            ..op.head.clone()
        };
        Ok(Some(vec![
            before_is,
            after_is,
            op.body(start),
            bodied(&loops, body),
        ]))
    }

    // A list told as its first entries, then what the rest gives:
    // `List(x) -> Joined(rest -> Op)`. `Joined` may be done in any order,
    // so what comes before is handed on and no call waits for another.
    fn gathered<'a>(
        &self,
        op: &Operation,
        values: impl Iterator<Item = &'a Expr>,
    ) -> Option<Vec<Expr>> {
        let list = |ty: &TypeExpr| stem(self.root(ty)) == "List";
        if !list(&op.output) || (op.inputs.len() == 1 && op.inputs.iter().any(list)) {
            return None;
        }
        let mut values: Vec<Expr> = values.cloned().collect();
        let mut again = false;
        for value in &mut values {
            again |= handed_on(value, op, &|given| self.repeats(op, given))?;
        }
        again.then_some(values)
    }

    // Whether `op` given these values is itself, not another passage to the
    // same type: none is of a type that only the other takes.
    fn repeats(&self, op: &Operation, given: &[Expr]) -> bool {
        let takes = |op: &Operation, name: &str| op.inputs.iter().any(|i| stem(i) == name);
        let is_other = |name: &str| {
            let of = |ty| stem(self.root(ty));
            let rooted = self.body(name).map(of);
            rooted.is_some_and(|root| op.inputs.iter().all(|i| of(i) != root)) || { &self.ops }
                .iter()
                .any(|o| o.name == op.name && takes(o, name))
        };
        !{ given }.iter().any(|e| match e {
            Expr::Constructor { name: of, .. }
            | Expr::MethodCall { method: of, .. }
            | Expr::FieldAccess { field: of, .. }
            | Expr::Ident(of) => !takes(op, &of.name) && is_other(&of.name),
            _ => false,
        })
    }

    // The arms that tell the values of a type apart, by name.
    fn variants(&self, of_type: &TypeExpr) -> Vec<TypeExpr> {
        let root = self.root(of_type);
        match (stem(root), held(root)) {
            ("Bool", []) => vec![ty("False"), ty("True")],
            ("Option", [one]) => vec![ty("None"), of("Some", vec![one.clone()])],
            ("Result", [ok, err]) => vec![of("Err", vec![err.clone()]), of("Ok", vec![ok.clone()])],
            (name, _) => self.cases(name).unwrap_or_default().to_vec(),
        }
    }

    // A list of digits read as a number: `List() -> Value = 0` and
    // `List(Int) -> Joined(Digits) -> Value = Int + base * …`. The laws of
    // the other operations speak of that value, which has no bound.
    fn valued(
        &self,
        op: &Operation,
        used: &mut [bool],
        done: &mut [bool],
    ) -> Result<Option<Bodies>, String> {
        let [carrier] = &op.inputs[..] else {
            return Ok(None);
        };
        if !self.is_digits(carrier) || stem(self.root(&op.output)) != "Int" {
            return Ok(None);
        }
        let carrier = stem(carrier);
        let of = |t: Term| call(&op.name, [t]);
        // The list may say that it is one of the carrier.
        let find = |list: Term| {
            let told = of(call(carrier, [list.clone()]));
            let plain = of(list);
            let mut laws = self.laws.iter();
            laws.position(|(l, _)| *l == plain || *l == told)
        };
        let (digit, rest) = (name("Int"), name(carrier));
        let one = call("List", [digit.clone()]);
        let nil = find(call("List", []));
        let front = find(call("Joined", [one, rest.clone()]));
        let back = find(call("Append", [rest.clone(), digit.clone()]));
        let (Some(nil), Some(step)) = (nil, front.or(back)) else {
            return Ok(None);
        };
        // The digit, and as many times the rest as the base says.
        let said = self.sum(&self.laws[step].1, op, &[digit, rest]);
        let mut said = said.ok_or(format!(
            "{carrier}: {} is no sum of products",
            self.laws[step].1
        ))?;
        let param = |at: usize| vec![number::Expr::Param(at)];
        let base = said.remove(&param(1)).filter(|b| *b > 1);
        let base = base.ok_or(format!("{carrier}: no base in {}", self.laws[step].1))?;
        if said != Poly::from([(param(0), 1)]) || base > 1 << 32 {
            return Err(format!("{carrier}: expected a digit and base * the rest"));
        }
        if self.laws[nil].1 != Number(0) {
            return Err(format!("{carrier}: no digit has to be worth 0"));
        }
        used[nil] = true;
        used[step] = true;
        // What a caller has to respect: a range, or another value.
        let mut most = Vec::new();
        let mut ends: BTreeMap<&str, (Option<i64>, Option<i64>)> = BTreeMap::new();
        for (i, (l, r)) in self.laws.iter().enumerate() {
            let (Call(test, args), true) = (l, is_true(r)) else {
                continue;
            };
            match (&test[..], &args[..]) {
                ("Ge", [Name(n), Number(low)]) => ends.entry(n).or_default().0 = Some(*low),
                ("Le", [Name(n), Number(high)]) => ends.entry(n).or_default().1 = Some(*high),
                ("Ge", [big, small]) if self.is_sum(big, op) && self.is_sum(small, op) => {
                    most.push((big, small));
                }
                _ => continue,
            }
            used[i] = true;
        }
        let mut specs = self.asked.take();
        for (at, other) in self.ops.iter().enumerate() {
            if std::ptr::eq(other, op) {
                done[at] = true;
                continue;
            }
            let mine = |t: &Term| matches!(t, Call(n, a) if *n == other.name && a.len() == other.inputs.len());
            let (mut found, mut start, mut steps) = (None, None, None);
            for (i, (l, r)) in self.laws.iter().enumerate() {
                let subject = match l {
                    Call(v, a) if *v == op.name && a.len() == 1 && mine(&a[0]) => &a[0],
                    l if mine(l) && self.root(&other.output) == &ty("Bool") => l,
                    _ => continue,
                };
                let Call(_, args) = subject else { continue };
                let range = |ty: &str| match ends.get(ty) {
                    Some((low, high)) => (low.unwrap_or(i64::MIN), high.unwrap_or(i64::MAX)),
                    None => (i64::MIN, i64::MAX),
                };
                let sum = |t: &Term, args: &[Term]| {
                    let sum = self.sum(t, op, args);
                    sum.ok_or(format!("{carrier}: `{t}` is no sum of products"))
                };
                let plain = |t: &Term| matches!(t, Name(_) | Field(..));
                if args.iter().all(plain) {
                    let mut spec = number::Spec {
                        head: other.head.clone(),
                        label: other.label.clone(),
                        op: self.asks(other, &range),
                        room: vec![],
                    };
                    spec.op.law = match r {
                        Call(lt, sides) if lt == "Lt" && std::ptr::eq(l, subject) => {
                            spec.op.negative = true;
                            number::plus(&sum(&sides[0], args)?, &sum(&sides[1], args)?, -1)
                        }
                        // No list is worth less than 0.
                        Call(max, sides) if max == "Maximum" && sides[1] == Number(0) => {
                            let at = args.iter().position(|a| *a == sides[0]);
                            let at =
                                at.ok_or(format!("{}: unknown value {}", other.label, sides[0]))?;
                            spec.op.params[at].range = (0, i64::MAX.into());
                            sum(&sides[0], args)?
                        }
                        r => sum(r, args)?,
                    };
                    for (big, small) in &most {
                        let sides = (self.sum(big, op, args), self.sum(small, op, args));
                        if let (Some(big), Some(small)) = sides {
                            spec.room.push(number::plus(&big, &small, -1));
                        }
                    }
                    found = Some(spec);
                } else if let [value, Call(m, n)] = &args[..] {
                    // By steps of one: nothing, then once more.
                    // `LimbsShift(0)` is 0.
                    let n = match &n[..] {
                        [Call(label, inner)] if label == m => inner,
                        _ => n,
                    };
                    let wrong = || format!("{}: cannot use {}", other.label, self.labels[i]);
                    let next = call("Sum", [name(m), Number(1)]);
                    match (m == &other.name, &n[..]) {
                        (true, [Number(0)]) if *r == of(value.clone()) => start = Some(value),
                        (true, [by]) if *by == next => {
                            let before = of(call(m, [value.clone(), name(m)]));
                            let by = match r {
                                Call(p, sides) if p == "Product" => match &sides[..] {
                                    [first, Number(by)] if *first == before => *by,
                                    _ => return Err(wrong()),
                                },
                                _ => return Err(wrong()),
                            };
                            let inputs = [value.clone(), name(m)];
                            let raised = number::Expr::Param(1);
                            let raised = number::Expr::Power(by.into(), Box::new(raised));
                            let mut asked = self.asks(other, &range);
                            asked.law = number::product(
                                &sum(&of(value.clone()), &inputs)?,
                                &number::atom(raised),
                            );
                            steps = Some(asked);
                        }
                        _ => return Err(wrong()),
                    }
                } else {
                    continue;
                }
                used[i] = true;
            }
            if let (Some(_), Some(op)) = (start, steps) {
                found = Some(number::Spec {
                    head: other.head.clone(),
                    label: other.label.clone(),
                    op,
                    room: vec![],
                });
            }
            if let Some(spec) = found {
                done[at] = true;
                specs.push(spec);
            }
        }
        let list = || var(carrier);
        // The value itself, for those that fit an Int.
        let (look, rest) = match front {
            Some(_) => (list().to("First"), list().by("Skip", 1)),
            None => (
                list().with("At", [list().to("Length")]),
                list().with("Take", [list().to("Length").by("Difference", 1)]),
            ),
        };
        let rest = rest.to(carrier).to(&op.name).by("Product", base as i64);
        let whole = var("Int").with("Sum", [rest]);
        let number = number::Number {
            base,
            front: front.is_some(),
        };
        let mut out = number::derive(&number, carrier, specs)?;
        out.push(op.body(look.holding(ty("Int"), int(0), whole)));
        Ok(Some(out))
    }

    // Whether a type is a list of digits.
    fn is_digits(&self, ty: &TypeExpr) -> bool {
        *self.root(ty) == of("List", vec![crate::made::ty("Int")])
    }

    // An operation on numbers and lists of digits, before its law is known.
    fn asks(&self, op: &Operation, range: &dyn Fn(&str) -> (i64, i64)) -> number::Op {
        number::Op {
            name: stem(&op.output).into(),
            params: op.inputs.iter().map(|ty| self.param(ty, range)).collect(),
            law: Poly::new(),
            negative: false,
        }
    }

    fn param(&self, ty: &TypeExpr, range: &dyn Fn(&str) -> (i64, i64)) -> number::Param {
        let list = self.is_digits(ty);
        let (low, high) = match stem(ty) {
            "Int" => (i64::MIN, i64::MAX),
            name => range(name),
        };
        number::Param {
            ty: stem(ty).into(),
            list,
            range: match list {
                true => (0, number::INF),
                false => (low.into(), high.into()),
            },
        }
    }

    // A sum of products of `inputs`, where a list stands for its value.
    fn sum(&self, t: &Term, value: &Operation, inputs: &[Term]) -> Option<Poly> {
        let param = |t: &Term| {
            let at = inputs.iter().position(|i| i == t)?;
            Some(number::atom(number::Expr::Param(at)))
        };
        match t {
            Name(n) if self.kind(n) == "Int" => param(t),
            Number(n) => Some(number::atom(number::Expr::Int((*n).into()))),
            Call(v, a) if *v == value.name && a.len() == 1 => param(&a[0]),
            Call(op, a) if a.len() == 2 => {
                let (x, y) = (
                    self.sum(&a[0], value, inputs)?,
                    self.sum(&a[1], value, inputs)?,
                );
                match &op[..] {
                    "Sum" => Some(number::plus(&x, &y, 1)),
                    "Difference" => Some(number::plus(&x, &y, -1)),
                    "Product" => Some(number::product(&x, &y)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // Whether it is one, whatever its inputs are.
    fn is_sum(&self, t: &Term, value: &Operation) -> bool {
        match t {
            Name(n) => self.kind(n) == "Int",
            Number(_) => true,
            Call(v, a) if *v == value.name => matches!(a[..], [Name(_) | Field(..)]),
            Call(op, a) => {
                ["Difference", "Product", "Sum"].contains(&&op[..])
                    && a.iter().all(|t| self.is_sum(t, value))
            }
            _ => false,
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
                asked.extend(op.inputs.iter().map(|ty| stem(ty).to_string()));
                asked.extend(holes_of(&pieces(text, &op.label)?));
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
            let root = self.kind(&op.name);
            if let (true, Some(some)) = (stem(input) == "String" && root == "String", some) {
                let mut all = Vec::new();
                for (i, (l, r)) in self.raw.iter().enumerate() {
                    let Some(text) = shape(l, &op.name) else {
                        continue;
                    };
                    if argument(r, some) == Some(text) {
                        used[i] = true;
                        all.push(pieces(text, &op.label)?);
                    }
                }
                if !all.is_empty() {
                    shapes.texts.insert(op.name.clone(), all);
                    found.push(at);
                }
            } else if stem(input) == "Int" && some == Some("Some") && root == "Int" {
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
    fn shaped(&self, used: &mut [bool], done: &mut [bool]) -> Result<Bodies, String> {
        let (mut shapes, mut found) = self.shapes(used)?;
        let mut any_text = false;
        for (at, op) in self.ops.iter().enumerate() {
            let [input] = &op.inputs[..] else { continue };
            if stem(self.root(input)) != "String" || self.kind(&op.name) != "List" {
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
                all.push((pieces(text, &op.label)?, said));
            }
            if !all.is_empty() {
                shapes.lists.insert(op.name.clone(), all);
                found.push(at);
            }
        }
        // What the law of any other text gives.
        let others = |op: &Operation, used: &mut [bool]| {
            let input = var(stem(&op.inputs[0]));
            let of = |(l, _): &(Expr, Expr)| argument(l, &op.name) == Some(&input);
            let at = self.raw.iter().position(of)?;
            used[at] = true;
            let mut value = self.raw[at].1.clone();
            put(&mut value, &input, &var("String"));
            Some(value)
        };
        // Without that law a text is refused by saying where it stopped being
        // one, and what was expected there.
        let refused = |op: &Operation| {
            let error = op.error().filter(|e| self.kind(e) == "String");
            error.map(str::to_string)
        };
        let whole = |name: &str, text: Form, keep: Option<Kept>| Rule {
            name: name.into(),
            way: Way::Whole(keep),
            text,
            fail: Some((Said::Fixed(""), Said::Fixed(""))),
        };
        let (mut spec, mut heads, mut checks) = (Vec::new(), Vec::new(), Vec::new());
        let mut told = false;
        for (at, op) in self.ops.iter().enumerate() {
            let [input] = &op.inputs[..] else { continue };
            if found.contains(&at) || stem(self.root(input)) != "String" {
                continue;
            }
            let input = stem(input);
            let mut rows: Vec<Told> = Vec::new();
            for (i, (l, r)) in self.raw.iter().enumerate() {
                if let Some(text) = shape(l, &op.name) {
                    if !used[i] {
                        rows.push((pieces(text, &op.label)?, r.clone(), text.clone()));
                    }
                }
            }
            // Any text is empty, or a text and a byte.
            let every = vec![vec![], pieces_of(&["String", "Byte"])];
            let by_byte = input == "String" && rows.iter().any(|r| r.0 == every[1]);
            let known = by_byte.then_some(&every).or(shapes.texts.get(input));
            let holes = |r: &Told| r.0.iter().any(|s| matches!(s, Shape::Hole(..)));
            if known.is_none() {
                if let Some(set) = shapes.peeled(op, &rows) {
                    if others(op, used) != Some(var("String")) {
                        return Err(format!("{}: no law says when to stop", op.label));
                    }
                    for (i, (l, _)) in self.raw.iter().enumerate() {
                        used[i] |= shape(l, &op.name).is_some();
                    }
                    done[at] = true;
                    let (from, to) = (format!("{}From", op.name), format!("{}To", op.name));
                    for (name, way) in [(&from, Way::Ahead), (&to, Way::Back)] {
                        spec.push(Rule {
                            name: name.clone(),
                            way,
                            text: vec![grammar::Piece::Star(vec![any(set.clone())])],
                            fail: None,
                        });
                    }
                    let start = || int(1).with(&from, [var(input)]);
                    let length = || var(input).to("Length");
                    let end = length().to("Position").with(&to, [var(input)]);
                    let kept = var(input).with("Substring", [start().to("From"), end.to("To")]);
                    let blank = start().with("Gt", [length()]);
                    heads.push(op.body(blank.choosing(kept, text(""))));
                    continue;
                }
            }
            if rows.is_empty() || (known.is_none() && !rows.iter().any(holes)) {
                continue;
            }
            // Every shape of the input has its law, or one says the rest.
            let other = others(op, used);
            let missing = known.map(|all| all.iter().find(|s| !rows.iter().any(|r| r.0 == **s)));
            let strange = |r: &&Told| known.is_some_and(|known| !known.contains(&r.0));
            let error = refused(op).filter(|_| other.is_none() && known.is_none());
            match (&other, missing, rows.iter().find(strange)) {
                (Some(_), ..) | (None, Some(None), None) => {}
                _ if error.is_some() || known.is_none() && op.wrapped() == Some("Some") => {}
                (_, Some(Some(shape)), _) => {
                    return Err(format!("{}: no law speaks of {}", op.label, quoted(shape)))
                }
                (_, _, Some(row)) => {
                    let shape = quoted(&row.0);
                    return Err(format!("{}: {shape} is no shape of {input}", op.label));
                }
                _ => return Err(format!("{}: no law speaks of any other {input}", op.label)),
            }
            let is_text = |s: &Shape| matches!(s, Shape::Hole(n, _) if n == "String");
            any_text |= rows.iter().any(|r| r.0.iter().any(is_text));
            for (i, (l, _)) in self.raw.iter().enumerate() {
                used[i] |= shape(l, &op.name).is_some();
            }
            done[at] = true;
            let says_rest = other.is_some();
            let mut rest = other;
            if known.is_none() {
                rest = rest.or(op.wrapped().map(|_| make("None", [])));
            }
            if known.is_none() || says_rest {
                // No text may have two of the shapes.
                let all = rows.iter().map(|r| r.0.clone()).collect();
                let name = format!("{}Shapes", op.name);
                let rule = whole(&name, shapes.choice(all)?, None);
                match &error {
                    Some(error) => {
                        told = true;
                        let why = var("ParseFail").part("String").to(error).to("Err");
                        let large = make(error, [text("too large for an Int")]).to("Err");
                        rest = Some(var("String").to(&name).stepping(why, large));
                        spec.push(rule);
                    }
                    None => checks.push(rule),
                };
            }
            heads.extend(self.told(op, &rows, rest, &mut spec)?);
        }
        if any_text {
            spec.push(Rule {
                name: "StringRead".into(),
                way: Way::Ahead,
                text: vec![grammar::Piece::Star(vec![any(0..=255)])],
                fail: Some((Said::Fixed(""), Said::Fixed(""))),
            });
        }
        for at in &found {
            done[*at] = true;
            let op = &self.ops[*at];
            let (label, name, input) = (&op.label, &op.name, stem(&op.inputs[0]));
            let other = others(op, used);
            let error = refused(op).filter(|_| other.is_none());
            told |= error.is_some();
            if other.is_none() && error.is_none() && op.wrapped() == Some("Ok") {
                return Err(format!("{label}: no law speaks of any other {input}"));
            }
            if let (None, None, Some(rows)) = (&other, op.wrapped(), shapes.lists.get(name)) {
                let all = shapes.texts.get(input).map_or(&[][..], |all| all);
                let said = |s: &&Vec<Shape>| rows.iter().any(|(row, _)| row == *s);
                match all.iter().find(|s| !said(s)) {
                    Some(shape) => {
                        return Err(format!("{label}: no law speaks of {}", quoted(shape)))
                    }
                    None if all.is_empty() => {
                        return Err(format!("{label}: no law speaks of any other {input}"))
                    }
                    None => {}
                }
            }
            let some = op.wrapped().unwrap_or("Some");
            // What is told of a text that is refused as `by`.
            let none = |by: &str| {
                let why = |e: String| var(by).part("String").to(&e).to("Err");
                error.clone().map_or(make("None", []), why)
            };
            if shapes.texts.contains_key(name) {
                let none = other.unwrap_or_else(|| none("ParseFail"));
                let read = var("String").to(&format!("{name}Whole"));
                heads.push(op.body(read.stepping(none, var("String").to(some))));
                continue;
            }
            let (read, refusal) = (format!("{name}Read"), format!("{name}Refused"));
            let entry = stem(&held(self.root(&ty(name)))[0]).to_string();
            let fields = self.fields(&entry).unwrap_or_default();
            let keep = Kept {
                error: refusal.clone(),
                fields: fields.iter().map(|f| stem(f).to_string()).collect(),
                entry,
            };
            spec.push(whole(&read, shapes.list(name)?, Some(keep)));
            let text = match input == "String" {
                true => var(input),
                false => var(input).to("String"),
            };
            let (none, some) = match op.wrapped() {
                None => (
                    other.unwrap_or_else(|| make("List", []).to(name)),
                    var(&read).to(name),
                ),
                Some(some) => {
                    let none = match other {
                        Some(other) if input != "String" && says(&other, "String") => {
                            let text = var(input).to("String");
                            text.told(vec![arm(ty("String"), other)])
                        }
                        Some(other) => other,
                        None => none(&refusal),
                    };
                    (none, var(&read).to(name).to(some))
                }
            };
            heads.push(op.body(text.to(&read).reading(&refusal, &read, none, some)));
        }
        for name in shapes.texts.keys() {
            let read = format!("{name}Read");
            // What is kept has to say where it starts.
            let kept = grammar::Piece::Keep(read.clone());
            let keeps = |rule: &Rule| grammar::holds(&rule.text, &|piece| *piece == kept);
            let sure = shapes.sure(name) && !spec.iter().any(keeps);
            spec.push(Rule {
                name: read.clone(),
                way: Way::Ahead,
                text: shapes.text(name)?,
                fail: (!sure).then_some((Said::Fixed(""), Said::Fixed(""))),
            });
            let text = vec![grammar::Piece::Call(read)];
            spec.push(whole(&format!("{name}Whole"), text, None));
        }
        for (name, set) in &shapes.bytes {
            spec.push(Rule {
                name: self.read(name),
                way: Way::Ahead,
                text: vec![any(set.iter().copied())],
                fail: Some((Said::Fixed(""), Said::Fixed(""))),
            });
        }
        if heads.is_empty() {
            return Ok(vec![]);
        }
        if told {
            for rule in &mut spec {
                rule.fail = rule.fail.map(|_| (Said::Expected, Said::Expected));
            }
        }
        if !checks.is_empty() {
            grammar::derive([spec.clone(), checks].concat())?;
        }
        let mut out = grammar::derive(spec)?;
        out.extend(heads);
        Ok(out)
    }

    // What each shape of a text gives. The fixed ones are told apart at
    // once, the others by reading their holes.
    fn told(
        &self,
        op: &Operation,
        rows: &[Told],
        other: Option<Expr>,
        spec: &mut Vec<Rule>,
    ) -> Result<Bodies, String> {
        let (name, input) = (&op.name, stem(&op.inputs[0]));
        if (rows.iter()).any(|r| matches!(&r.0[..], [Shape::Hole(n, _), _] if n == input)) {
            return self.counted(op, rows);
        }
        let (mut fixed, mut open) = (Vec::new(), Vec::new());
        for (shape, value, text) in rows {
            match (shape.iter().any(|s| matches!(s, Shape::Hole(..))), text) {
                (false, Expr::StringLit { value: text, .. }) => {
                    fixed.push(arm_of(text, value.clone()));
                }
                _ => open.push((shape, value)),
            }
        }
        let mut heads = Vec::new();
        let mut rest = other;
        let part = format!("{name}Part");
        for (at, (shape, value)) in open.iter().enumerate().rev() {
            let case = format!("{name}Shape{}", at + 1);
            let (value_said, mut value) = (*value, (*value).clone());
            elide(&mut value, &op.output);
            let (mut text, mut given, mut taken) = (Vec::new(), Vec::new(), Vec::new());
            for piece in *shape {
                let Shape::Hole(of, number) = piece else {
                    text.push(piece.clone());
                    continue;
                };
                let alias = format!("{case}{of}{}", number.as_deref().unwrap_or(""));
                let hole = hole_of(of, number);
                let read = self.read(of);
                if !any_within(&value, &mut |e| *e == hole) {
                    text.push(Shape::As(vec![grammar::Piece::Call(read)]));
                    continue;
                }
                put(&mut value, &hole, &var(&alias));
                text.push(Shape::As(vec![grammar::Piece::Keep(read)]));
                heads.push(named(&alias, ty(of)));
                let part = var(&case).by("At", given.len() as i64 + 1).to(&part);
                given.push(match self.kind(of) == "Int" {
                    true => part
                        .by("ByteAt", 1)
                        .to(&format!("{name}PartByte"))
                        .to(&alias),
                    false => part.to(&alias),
                });
                taken.push(ty(&alias));
            }
            let shapes = Shapes {
                laws: self,
                texts: BTreeMap::new(),
                bytes: BTreeMap::new(),
                lists: BTreeMap::new(),
            };
            let refused = format!("{case}Refused");
            spec.push(Rule {
                name: case.clone(),
                way: Way::Whole(Some(Kept {
                    error: refused.clone(),
                    entry: "String".into(),
                    fields: vec![],
                })),
                text: shapes.sequence(&text)?,
                fail: Some((Said::Fixed(""), Said::Fixed(""))),
            });
            // What another constructor gives is a plain number or text here.
            let other = match &value {
                Expr::Ident(_) => true,
                Expr::MethodCall { method, .. } => self.types.contains_key(&method.name),
                _ => false,
            };
            let value = match stem(self.root(&op.output)) {
                "Int" if other => value.by("Sum", 0),
                "String" if other => said(value),
                _ => value,
            };
            let (value_of, read) = (format!("{case}Value"), format!("{case}Read"));
            heads.push(named(&value_of, op.output.clone()));
            heads.push(passage(taken, ty(&value_of), value));
            let call = pipe(&value_of, given).to(&read);
            let fits = self.fits(op, &case, shape, value_said, &mut heads);
            // A text of the type that has no other shape has the last one.
            let last = || make("List", []).to(&case).to(&read);
            let other = rest.clone().unwrap_or_else(last);
            let mut kept = var(&case).to(&read);
            if fits && rest.is_some() {
                let fits = var(&case).to(&format!("{case}Fits"));
                kept = fits.choosing(other.clone(), kept);
            }
            heads.push(named(&read, op.output.clone()));
            heads.push(passage(vec![ty(&case)], ty(&read), call));
            rest = Some((var("String").to(&case)).reading(&refused, &case, other, kept));
        }
        if !open.is_empty() {
            heads.push(named(&part, ty("String")));
            heads.push(unless(&part, "String", text("")));
            let byte = format!("{name}PartByte");
            heads.push(named(&byte, ty("Int")));
            heads.push(unless(&byte, "Byte", int(0)));
        }
        let rest = match rest {
            Some(rest) => rest,
            // The last fixed text is what is left.
            None => {
                let last = fixed.pop().ok_or(format!("{}: no law", op.label))?;
                last.body.exprs.into_iter().next().expect("a value")
            }
        };
        let body = match fixed.is_empty() {
            true => rest,
            false => {
                fixed.push(arm(ty("String"), rest));
                var("String").told(fixed)
            }
        };
        let told = format!("{name}Told");
        heads.push(named(&told, op.output.clone()));
        heads.push(passage(vec![ty("String")], ty(&told), body));
        heads.push(op.body(var(input).to("String").to(&told)));
        Ok(heads)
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
        heads: &mut Bodies,
    ) -> bool {
        let worth = op.wrapped().and_then(|some| argument(value, some));
        let worth = worth.and_then(|v| linear(&Term::new(v).ok()?));
        let Some((0, terms)) = worth.filter(|_| self.kind(&op.name) == "Int") else {
            return false;
        };
        let [(sign @ (1 | -1), Call(worth, args))] = &terms[..] else {
            return false;
        };
        let [Name(hole)] = &args[..] else {
            return false;
        };
        let reads = |o: &&Operation| o.name == *worth && o.takes(hole);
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
        let at = format!("{}At", op.name);
        let [below, digits, fits, next] =
            ["Below", "Digits", "Fits", "Next"].map(|part| format!("{case}{part}"));
        // Going by negative numbers reaches the least Int too.
        let end = match sign {
            1 => (var(&below).with("Lt", [int(0).by("Difference", i64::MAX)])).to("Not"),
            _ => make("True", []),
        };
        let safe = (1..).take_while(|n| base.checked_pow(*n).is_some()).count();
        let held = || {
            var(case)
                .by("At", 1)
                .to(&format!("{}Part", op.name))
                .to("String")
        };
        let again = int(0).to(&below).with(&fits, [int(1).to(&at), held()]);
        let short = held().to("Length").by("Le", safe as i64);
        let digit = var("Byte").to("String").to(&digits).to(worth);
        let more = var(&below).by("Product", base).with("Difference", [digit]);
        let more = more.with(&next, [var(&at), var(&below), var("String")]);
        let byte = var("String").with("ByteAt", [var(&at)]);
        let on = [var(&at).by("Sum", 1).to(&at), var("String")];
        let on = var("Int").to(&below).with(&fits, on);
        let same = var("Int").by("Quotient", base).with("Eq", [var(&below)]);
        heads.extend([
            named(&digits, ty(hole)),
            named(&below, ty("Int")),
            named(&fits, ty("Bool")),
            passage(
                vec![ty(case)],
                ty(&fits),
                short.choosing(again, make("True", [])),
            ),
            passage(
                vec![ty(&at), ty(&below), ty("String")],
                ty(&fits),
                byte.holding(ty("Byte"), end, more),
            ),
            named(&next, ty("Bool")),
            passage(
                vec![ty("Int"), ty(&at), ty(&below), ty("String")],
                ty(&next),
                same.choosing(make("False", []), on),
            ),
            named(&at, ty("Int")),
        ]);
        true
    }

    // `{X}{Digit}` from what `X` gives: one byte after the other.
    fn counted(&self, op: &Operation, rows: &[Told]) -> Result<Bodies, String> {
        let (name, input) = (&op.name, stem(&op.inputs[0]));
        let wrong = |r: &Told| format!("{}: cannot use the law of {}", op.label, quoted(&r.0));
        let is_byte = |s: &Shape| match s {
            Shape::Hole(n, None) if self.kind(n) == "Int" => Some(n.clone()),
            Shape::Hole(n, None) if self.single(n) => Some(n.clone()),
            _ => None,
        };
        let [at, before, byte, first, next, rest, start] =
            ["At", "Before", "Byte", "First", "Next", "Rest", "Start"]
                .map(|part| format!("{name}{part}"));
        // A digit of several shapes is a text of one byte.
        let mut digits = rows.iter().filter_map(|r| is_byte(r.0.last()?));
        let digit = digits.find(|n| self.kind(n) == "String");
        let handed = |e: Expr| match digit {
            Some(_) => e.to("String").to(&byte),
            None => e.to(&byte),
        };
        // It goes by its name, for the passages from it to be found.
        let mut own = rows.iter().filter_map(|r| is_byte(r.0.last()?));
        let own = own.next().unwrap_or_default();
        let is_byte = |s: &Shape| is_byte(s).filter(|n| digit.is_some() || *n == own);
        let (mut begin, mut step) = (None, None);
        for row in rows {
            let mut value = row.1.clone();
            let (slot, body) = match &row.0[..] {
                [] => (&mut begin, passage(vec![], ty(&first), value)),
                [one] => {
                    let of = is_byte(one).ok_or(wrong(row))?;
                    put(&mut value, &var(&of), &var(&byte));
                    // The digit as it is, a number of another type.
                    if value == var(&byte) && stem(self.root(&op.output)) == "Int" {
                        value = value.by("Sum", 0);
                    }
                    (&mut begin, passage(vec![ty(&byte)], ty(&first), value))
                }
                [Shape::Hole(_, None), last] => {
                    let of = is_byte(last).ok_or(wrong(row))?;
                    put(&mut value, &var(input).to(name), &var(&before));
                    put(&mut value, &var(&of), &var(&byte));
                    if says(&value, input) {
                        return Err(wrong(row));
                    }
                    let inputs = vec![ty(&before), ty(&byte)];
                    (&mut step, passage(inputs, ty(&next), value))
                }
                _ => return Err(wrong(row)),
            };
            if slot.replace((row.0.len(), body)).is_some() {
                return Err(wrong(row));
            }
        }
        let missing = format!("{}: no law gives its first value", op.label);
        let (Some((from, one)), Some((_, step))) = (begin, step) else {
            return Err(missing);
        };
        let starts = |byte: Expr| handed(byte).to(&first).to(&start);
        let begin = match from {
            0 => make(&first, []).to(&start),
            _ => (var("String").by("ByteAt", 1)).holding(
                ty("Byte"),
                starts(int(0).to("Byte")),
                starts(var("Byte")),
            ),
        };
        let types = [&before, &first, &next, &rest, &start];
        let mut out: Bodies = types.map(|t| named(t, op.output.clone())).into();
        let look = var("String").with("ByteAt", [var(&at)]);
        let more = var(&before).with(&next, [handed(var("Byte"))]).to(&before);
        let more = more.with(&rest, [var(&at).by("Sum", 1).to(&at), var("String")]);
        let text = || var(input).to("String");
        let whole = text().to(&start).to(&before);
        let whole = whole.with(&rest, [make(&at, [int(from as i64 + 1)]), text()]);
        out.extend([
            named(&at, ty("Int")),
            named(&byte, ty(digit.as_deref().unwrap_or(&own))),
            one,
            step,
            passage(
                vec![ty(&at), ty(&before), ty("String")],
                ty(&rest),
                look.holding(ty("Byte"), var(&before), more),
            ),
            passage(vec![ty("String")], ty(&start), begin),
            op.body(whole.to(name)),
        ]);
        Ok(out)
    }

    // Whether every text of a type is one byte.
    fn single(&self, of: &str) -> bool {
        let read = self.ops.iter().find(|o| o.name == of && o.takes("String"));
        let rows = read.and_then(|o| self.rows(o).ok()).unwrap_or_default();
        let one = |(shape, _): &(Vec<Shape>, Term)| match &shape[..] {
            [Shape::Byte(_)] => true,
            [Shape::Hole(n, None)] => self.kind(n) == "Int",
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
        let label = &op.label;
        if !op.takes("String") || op.output != ty(&op.name) || self.kind(&op.name) != "String" {
            return Ok(None);
        }
        let itself = |e: &Expr| argument(e, &op.name) == Some(&var("String"));
        let rest = Shape::Hole("String".into(), None);
        let (mut block, mut ends, mut laws) = (None, Vec::new(), Vec::new());
        for (i, (l, r)) in self.raw.iter().enumerate() {
            let Some(text) = shape(l, &op.name) else {
                continue;
            };
            let mut shape = pieces(text, label)?;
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
                Expr::FormatLit { parts, .. } => match &parts[..] {
                    [parts @ .., LitPart::Interp(last)] if itself(last) => phrase(parts.to_vec()),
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
                return Err(format!("{label}: no law speaks of {shape}"));
            }
        }
        if let Some((shape, _)) = ends.get(block.0.len()) {
            return Err(format!("{label}: two laws speak of {}", quoted(shape)));
        }
        laws.into_iter().for_each(|i| used[i] = true);
        Ok(Some(Blocks { op, block, ends }))
    }

    // What the blocks and the end give, from the bytes at their place.
    fn forwards(&self, blocks: &Blocks) -> Bodies {
        let name = &blocks.op.name;
        let length = blocks.block.0.len() as i64;
        let [at_name, byte, end_name] = ["At", "Byte", "End"].map(|part| format!("{name}{part}"));
        let mut heads = Vec::new();
        let mut given = |part: &str, (shape, value): &(Vec<Shape>, Expr)| {
            let mut value = value.clone();
            let (mut all, mut bytes) = (Vec::new(), Vec::new());
            let made = format!("{name}{part}");
            for (at, piece) in shape.iter().enumerate() {
                let alias = format!("{made}{}", at + 1);
                if let Shape::Hole(of, number) = piece {
                    put(&mut value, &hole_of(of, number), &var(&alias));
                }
                heads.push(named(&alias, ty("Byte")));
                let place = var(&at_name).by("Sum", at as i64);
                bytes.push(var("String").with("ByteAt", [place]).to(&byte).to(&alias));
                all.push(ty(&alias));
            }
            heads.push(named(&made, ty("String")));
            heads.push(passage(all, ty(&made), value));
            said(pipe(&made, bytes))
        };
        let block = given("Block", &blocks.block);
        let ends = blocks.ends.iter().enumerate();
        let ends = ends.map(|(left, end)| given(&format!("End{left}"), end));
        let mut ends = ends.collect::<Vec<_>>();
        let last = ends.pop().expect("a last end");
        let end = match ends.is_empty() {
            true => last,
            false => {
                let arms = ends.into_iter().enumerate();
                let mut arms: Vec<_> = arms.map(|(left, end)| arm_at(left as i64, end)).collect();
                arms.push(arm(ty("Int"), last));
                var("String")
                    .to("Length")
                    .by("Remainder", length)
                    .told(arms)
            }
        };
        let count = |all: Expr| all.by("Quotient", length);
        let after = count(var("String").to("Length")).by("Product", length);
        let after = after.by("Sum", 1).to(&at_name);
        let after = after.with(&end_name, [var("String")]);
        heads.extend([
            named(&byte, ty("Int")),
            unless(&byte, "Byte", int(0)),
            named(&end_name, ty("String")),
            passage(vec![ty(&at_name), ty("String")], ty(&end_name), end),
        ]);
        heads.extend(halves(name, length, block));
        let body = spans(name, count).with("Joined", [after]);
        heads.push(blocks.op.body(body));
        heads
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
    ) -> Result<Option<Bodies>, String> {
        let (name, label) = (&op.name, &op.label);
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
        let mut heads = Vec::new();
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
                    return Err(format!("{label}: two texts may be written alike"));
                }
            }
        }
        // The message of a refused text, and what becomes of it.
        let error = op.error();
        if error.is_some_and(|e| self.kind(e) != "String") {
            let input = stem(input);
            return Err(format!("{label}: no law speaks of any other {input}"));
        }
        let refused = |said: Expr| match error {
            None => make("None", []),
            Some(error) => said.to(error).to("Err"),
        };
        let [at, byte, built, checked, place, unwritten] =
            ["At", "Byte", "Built", "Checked", "Place", "Unwritten"]
                .map(|part| format!("{name}{part}"));
        let string = || var("String");
        let size_of = || string().to("Length");
        let n_blocks = length as i64;
        let mut body: Option<Expr> = None;
        for (n, (sets, value)) in ends.iter().enumerate().rev() {
            let size = sets.len() as i64;
            let case = format!("{name}Case{}", n + 1);
            let [case_built, wrong] = ["Built", "Wrong"].map(|part| format!("{case}{part}"));
            let [right, wanted] = ["Right", "Wanted"].map(|part| format!("{name}{part}{}", n + 1));
            let mut all = spans(name, |all| {
                all.by("Difference", size).by("Quotient", n_blocks)
            });
            if size > 0 {
                let end = size_of().by("Difference", size - 1).to(&at);
                all = all.with("Joined", [end.with(value, [string()])]);
            }
            let (is_right, is_wanted) = placed(name, &right, &block.0, sets);
            // A place of the end counts from 1, those of the blocks do not.
            let from_end = || {
                let far = var(&at).with("Difference", [size_of()]);
                far.by("Sum", size).to(&place)
            };
            let expected = phrase(vec![
                raw("expected "),
                hole(from_end().with(&wanted, [var(&at)])),
                raw(" at "),
                hole(var(&at)),
            ]);
            let on = var(&at).by("Sum", 1).to(&at).with(&wrong, [string()]);
            let here = string().with("ByteAt", [var(&at)]).to(&byte);
            let here = here.with(&right, [from_end(), var(&at)]);
            let more = phrase(vec![raw("expected more at "), hole(var(&at))]);
            let rest = size_of().by("Difference", size);
            let full = rest.by("Remainder", n_blocks).by("Eq", 0);
            let read = string().to(&case_built).to(&built);
            let read = read.with(&checked, [string()]);
            heads.extend([
                named(&case, op.output.clone()),
                named(&case_built, ty("String")),
                named(&wrong, ty("String")),
                passage(vec![ty("String")], ty(&case_built), said(all)),
                passage(
                    vec![ty(&at), ty("String")],
                    ty(&wrong),
                    var(&at)
                        .with("Gt", [size_of()])
                        .choosing(here.choosing(expected, on), full.choosing(more, text(""))),
                ),
                named(&right, ty("Bool")),
                named(&wanted, ty("String")),
                passage(vec![ty(&at), ty(&byte), ty(&place)], ty(&right), is_right),
                passage(vec![ty(&at), ty(&place)], ty(&wanted), is_wanted),
                passage(
                    vec![ty("String")],
                    ty(&case),
                    (int(1).to(&at).with(&wrong, [string()]).to("String"))
                        .told(vec![arm_of("", read), arm(ty("String"), refused(string()))]),
                ),
            ]);
            let this = string().to(&case).to(&unwritten);
            let Some(others) = body else {
                body = Some(this);
                continue;
            };
            let left = sets.len() % length;
            let mut test = size_of().by("Remainder", n_blocks).by("Eq", left as i64);
            for (nth, set) in sets.iter().enumerate().filter(|(_, set)| set.len() == 1) {
                let place = size_of().by("Difference", size - 1 - nth as i64);
                let same = string().with("ByteAt", [place]).to(&byte);
                test = test.with("And", [same.by("Eq", set[0].into())]);
            }
            body = Some(test.choosing(others, this));
        }
        let writer = &blocks.op.name;
        heads.extend([
            named(&built, ty("String")),
            named(&byte, ty("Int")),
            named(&place, ty("Int")),
            unless(&byte, "Byte", int(0)),
        ]);
        let one = said(var(&at).with(&block.1, [string()]));
        heads.extend(halves(name, n_blocks, one));
        let again = var(&built).to(writer).to("String").with("Eq", [string()]);
        let never = refused(text("no text is written this way"));
        heads.extend([
            named(&checked, op.output.clone()),
            passage(
                vec![ty(&built), ty("String")],
                ty(&checked),
                again.choosing(never, var(&built).to(name).to(some)),
            ),
            named(&unwritten, op.output.clone()),
            passage(
                vec![ty("String")],
                ty(&unwritten),
                body.ok_or("no end to read")?,
            ),
            op.body(var(stem(input)).to("String").to(&unwritten)),
        ]);
        Ok(Some(heads))
    }

    // One block read back: the bytes that each place may hold, and the
    // constructor that gives what was written there.
    fn unwritten(
        &self,
        op: &Operation,
        part: &str,
        (shape, value): &(Vec<Shape>, Expr),
        heads: &mut Bodies,
    ) -> Result<(Vec<Vec<u8>>, String), String> {
        let label = &op.label;
        let part = format!("{}{part}", op.name);
        let parts = match value {
            Expr::FormatLit { parts, .. } => parts.clone(),
            Expr::StringLit { value, .. } => vec![raw(value)],
            value => vec![hole(value.clone())],
        };
        let mut left = shape.iter();
        let (mut sets, mut texts) = (Vec::new(), Vec::new());
        for piece in parts {
            let value = match piece {
                LitPart::Static(text) => {
                    sets.extend(text.bytes().map(|b| vec![b]));
                    continue;
                }
                LitPart::Interp(value) => Term::new(&value)?,
            };
            let wrong = || format!("{label}: nothing reads back what a hole says");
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
            let mut writers = self.ops.iter();
            let writer = writers.find(|o| o.name == *writer && o.inputs.len() == 2);
            let writer = writer.ok_or_else(wrong)?;
            let (_, reader) = self.reader(writer).ok_or_else(wrong)?;
            let digits = self.digits(writer, reader)?;
            // The bytes from the one that counts most, and nothing between.
            let number = match number {
                Call(to, of) if to == stem(&writer.inputs[0]) && of.len() == 1 => &of[0],
                number => number,
            };
            let (start, mut terms) = linear(number).ok_or_else(wrong)?;
            terms.sort_by_key(|t| std::cmp::Reverse(t.0));
            let least = terms.last().map_or(0, |t| t.0);
            let mut most = 0i64;
            let one = format!("{part}Text{}", texts.len() + 1);
            let of_number = format!("{one}Number");
            let mut bytes = Vec::new();
            for (n, (times, of)) in terms.iter().enumerate() {
                let next = left.next().and_then(Shape::hole);
                let after = terms
                    .get(n + 1)
                    .map_or(Some(*times), |t| t.0.checked_mul(256));
                if start != 0 || least < 1 || next != Some(of.expr()) || after != Some(*times) {
                    return Err(wrong());
                }
                most = times
                    .checked_mul(255)
                    .and_then(|t| t.checked_add(most))
                    .ok_or_else(wrong)?;
                let byte = var(&of_number).by("Quotient", *times).by("Remainder", 256);
                bytes.push(hole(byte.to("Byte").to("String")));
            }
            let room = u32::try_from(width)
                .ok()
                .and_then(|w| digits.base.checked_pow(w));
            if room.is_none_or(|room| most >= room) {
                return Err(format!(
                    "{label}: {width} digits do not hold what a hole says"
                ));
            }
            let of_digits = format!("{one}Digits");
            heads.extend([
                named(&one, ty("String")),
                named(&of_digits, reader.inputs[0].clone()),
                named(&of_number, ty("Int")),
                passage(
                    vec![ty(&of_digits)],
                    ty(&of_number),
                    var(&of_digits).to(&reader.name).by("Sum", 0),
                ),
                passage(vec![ty(&of_number)], ty(&one), phrase(bytes)),
            ]);
            let at = |place: i64| var(&format!("{}At", op.name)).by("Sum", place);
            let from = sets.len() as i64;
            let ends = [at(from).to("From"), at(from + width - 1).to("To")];
            let read = var("String").with("Substring", ends);
            texts.push(read.to(&of_digits).to(&of_number).to(&one));
            let bytes = digits
                .runs
                .iter()
                .flat_map(|(from, to, shift)| from + shift..=to + shift);
            let mut set = bytes.map(|b| b as u8).collect::<Vec<_>>();
            set.sort();
            sets.extend((0..width).map(|_| set.clone()));
        }
        if left.next().is_some() {
            return Err(format!("{label}: {} is not written in full", quoted(shape)));
        }
        let body = texts.into_iter().reduce(|a, b| a.with("Joined", [b]));
        let at = ty(&format!("{}At", op.name));
        heads.push(named(&part, ty("String")));
        heads.push(passage(
            vec![at, ty("String")],
            ty(&part),
            body.map_or(text(""), said),
        ));
        Ok((sets, part))
    }

    // `Int -> Text -> Read = Int`: the text that is read back as a number,
    // and the shortest of several. What is read is a sum of digits, each
    // times what all the values of the next ones come to, so that a digit
    // is what is left of a quotient. A last law may ask for a length.
    fn written(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Bodies>, String> {
        let (input, width) = match &op.inputs[..] {
            [input] => (stem(input), None),
            [input, width] => (stem(input), Some(stem(width))),
            _ => return Ok(None),
        };
        let (name, label) = (&op.name, &op.label);
        let whole = |ty: &TypeExpr| stem(self.root(ty)) == "Int";
        if !op.inputs.iter().all(whole) || op.output != ty(name) || self.kind(name) != "String" {
            return Ok(None);
        }
        let number = Name(input.into());
        let inputs = op.inputs.iter().map(|i| Name(stem(i).into()));
        let of_number = call(name, inputs.collect::<Vec<_>>());
        let Some((law, reader)) = self.reader(op) else {
            return Ok(None);
        };
        used[law] = true;
        if let Some(width) = width {
            let length = call("Length", [of_number]);
            let said = call("Ge", [length, Name(width.into())]);
            let mut laws = self.laws.iter();
            let law = laws.position(|(l, r)| *l == said && is_true(r));
            let missing = || format!("{label}: no law says what {width} does");
            used[law.ok_or_else(missing)?] = true;
        }
        // The numbers that a caller may hand.
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        for (i, (l, r)) in self.laws.iter().enumerate() {
            let Call(test, args) = l else { continue };
            match (&test[..], &args[..]) {
                ("Ge", [of, Number(n)]) if *of == number && is_true(r) => low = *n,
                ("Le", [of, Number(n)]) if *of == number && is_true(r) => high = *n,
                _ => continue,
            }
            used[i] = true;
        }
        let rows = self.rows(reader)?;
        let less = |n: Expr| int(0).with("Difference", [n]);
        let spelled = |below: Expr, given: Option<Expr>| {
            let below = below.to(&format!("{name}Negative"));
            below.with(&format!("{name}Spelled"), given)
        };
        if self.last(reader, &rows).is_some() {
            let (mut heads, given) = self.counted_digits(op, reader, width, 0)?;
            if low < 0 {
                return Err(format!("{label}: no text is read as a negative {input}"));
            }
            heads.push(op.body(said(spelled(less(var(input)), given))));
            return Ok(Some(heads));
        }
        let mut heads = Vec::new();
        let mut choices = Vec::new();
        for (at, (shape, value)) in rows.iter().enumerate() {
            let wrong = || format!("{label}: cannot write {} back", quoted(shape));
            let (start, terms) = linear(value).ok_or_else(wrong)?;
            // One hole of any number of digits.
            if let [(sign @ (1 | -1), Call(of, args))] = &terms[..] {
                let of =
                    |o: &&Operation| o.name == *of && matches!(&args[..], [Name(n)] if o.takes(n));
                let digits = self.ops.iter().find(of).ok_or_else(wrong)?;
                if self.last(digits, &self.rows(digits)?).is_some() {
                    if start != 0 {
                        return Err(wrong());
                    }
                    let fixed = shape.len() - 1;
                    let (found, given) = self.counted_digits(op, digits, width, fixed as i64)?;
                    if heads.is_empty() {
                        heads = found;
                    } else if heads != found {
                        return Err(wrong());
                    }
                    let (below, ends) = match sign {
                        1 => (less(var(input)), (0, i64::MAX)),
                        _ => (var(input), (i64::MIN, 0)),
                    };
                    let spelled = spelled(below, given);
                    let text = filled(shape, |_| Some(spelled.clone()));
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
                digits.push((factor, of.expr(), runs));
            }
            digits.sort_by_key(|d| std::cmp::Reverse(d.0));
            let (mut factor, mut least) = (1, start);
            let mut holes = Vec::new();
            for (n, (times, of, runs)) in digits.iter().enumerate().rev() {
                let (from, to) = (runs[0].0, runs[runs.len() - 1].1);
                if *times != factor {
                    return Err(format!(
                        "{label}: a digit counts {times} times in {}, and {factor} would leave no gap",
                        quoted(shape)
                    ));
                }
                factor = factor.checked_mul(to - from + 1).ok_or_else(wrong)?;
                least += times * from;
                let digit = format!("{name}Digit{}At{}", at + 1, n + 1);
                let worth = format!("{digit}Worth");
                let bytes = runs.iter().rev().map(|(_, to, shift)| {
                    let byte = match shift {
                        0 => var(&worth),
                        n => moved(var(&worth), *n),
                    };
                    (*to, byte.to("Byte").to("String"))
                });
                let body = by_run(bytes, || var(&worth));
                heads.extend([
                    named(&digit, ty("String")),
                    named(&worth, ty("Int")),
                    passage(vec![ty(&worth)], ty(&digit), body),
                ]);
                holes.push((of.clone(), *times, to - from + 1, from, digit));
            }
            let most = least + (factor - 1);
            let text = filled(shape, |hole| {
                let (_, times, many, from, digit) = holes.iter().find(|h| h.0 == *hole)?;
                let step = |value: Expr, op: &str, n: i64, none: i64| match n == none {
                    true => value,
                    false => value.by(op, n),
                };
                let value = step(var(input), "Difference", least, 0);
                let mut value = step(value, "Quotient", *times, 1);
                if times * many != factor {
                    value = value.by("Remainder", *many);
                }
                let value = step(value, "Sum", *from, 0);
                Some(value.to(&format!("{digit}Worth")).to(digit))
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
                return Err(format!("{label}: two texts of one length are read alike"));
            }
        }
        let mut left = vec![(low, high)];
        let mut body = Vec::new();
        for (_, (from, to), text) in choices {
            let inside = left.iter().any(|(a, b)| *a.max(&from) <= *b.min(&to));
            if !inside {
                continue;
            }
            let mut tests = Vec::new();
            if left[0].0 < from {
                tests.push(var(input).by("Ge", from));
            }
            if left[left.len() - 1].1 > to {
                tests.push(var(input).by("Le", to));
            }
            let mut next = Vec::new();
            for (a, b) in left {
                if a < from {
                    next.push((a, b.min(from - 1)));
                }
                if b > to {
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
                &i64::MIN => format!("{label}: no text is read as a negative {input}"),
                gap => format!("{label}: no text is read as {gap}"),
            });
        }
        let (_, last) = body.pop().ok_or(format!("{label}: no text to write"))?;
        let body = body.into_iter().rev().fold(last, |rest, (tests, text)| {
            let test = tests.into_iter().reduce(|a, b| a.with("And", [b]));
            test.expect("a test").choosing(rest, text)
        });
        heads.push(op.body(body));
        Ok(Some(heads))
    }

    // The constructor that reads back what another writes, by the law that
    // says so.
    fn reader(&self, op: &Operation) -> Option<(usize, &Operation)> {
        let value = Name(stem(&op.inputs[0]).into());
        let inputs = op.inputs.iter().map(|i| Name(stem(i).into()));
        let text = call(&op.name, inputs.collect::<Vec<_>>());
        let name = ty(&op.name);
        let back = |(l, r): &(Term, Term)| {
            let Call(read, args) = l else { return None };
            let read = |o: &&Operation| {
                let next = |ty: &&TypeExpr| self.body(stem(ty));
                let mut chain = std::iter::successors(Some(&name), next);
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
        width: Option<&str>,
        less: i64,
    ) -> Result<(Bodies, Option<Expr>), String> {
        let name = &op.name;
        let Digits { base, runs, empty } = self.digits(op, digits)?;
        let [last, left, negative, spelled] =
            ["Last", "Left", "Negative", "Spelled"].map(|part| format!("{name}{part}"));
        let remainder = || var(&negative).by("Remainder", base);
        let bytes = runs.iter().rev().map(|(_, to, shift)| {
            let byte = moved(int(0), *shift).with("Difference", [remainder()]);
            (*to, byte.to("Byte").to("String"))
        });
        let digit = by_run(bytes, || int(0).with("Difference", [remainder()]));
        let (more, mut test, none) = match empty {
            true => (0, var(&negative).by("Eq", 0), text("")),
            false => (
                1,
                var(&negative).by("Quotient", base).by("Eq", 0),
                var(&negative).to(&last),
            ),
        };
        let mut heads = Vec::new();
        let mut inputs = vec![ty(&negative)];
        let (mut next, mut given) = (None, None);
        if let Some(width) = width {
            test = test.with("And", [var(&left).by("Le", more)]);
            heads.push(named(&left, ty("Int")));
            inputs.insert(0, ty(&left));
            next = Some(var(&left).by("Difference", 1).to(&left));
            let width = match less {
                0 => var(width),
                n => var(width).by("Difference", n),
            };
            given = Some(width.to(&left));
        }
        let before = var(&negative).by("Quotient", base).to(&negative);
        let before = before.with(&spelled, next);
        let both = before.with("Joined", [var(&negative).to(&last)]);
        heads.extend([
            named(&last, ty("String")),
            named(&negative, ty("Int")),
            named(&spelled, ty("String")),
            passage(vec![ty(&negative)], ty(&last), digit),
            passage(inputs, ty(&spelled), test.choosing(both, none)),
        ]);
        Ok((heads, given))
    }

    // How a text is read digit by digit.
    fn digits(&self, op: &Operation, digits: &Operation) -> Result<Digits, String> {
        let label = &op.label;
        let rows = self.rows(digits)?;
        let input = stem(&digits.inputs[0]);
        let wrong = || format!("{label}: {input} is not read digit by digit");
        let (digit, value) = self.last(digits, &rows).ok_or_else(wrong)?;
        // The digit alone, or as another constructor reads it.
        let worth = |t: &Term| match t {
            Call(reads, args) if args[..] == [Name(digit.into())] => Some(Some(reads.clone())),
            t => (*t == Name(digit.into())).then_some(None),
        };
        let before = call(&digits.name, [Name(input.into())]);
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
                "{label}: in base {base} a {digit} has to be worth 0 to {}",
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
        let of = match hole {
            Name(of) => of,
            Field(of, _) => match &**of {
                Name(of) => of,
                _ => return None,
            },
            _ => return None,
        };
        let bytes = |ty: &str| {
            let all = self.bytes(ty)?;
            let (from, to) = (i64::from(*all.first()?), i64::from(*all.last()?));
            (all.len() as i64 == to - from + 1).then_some((from, to))
        };
        let Some(reads) = reads else {
            let (from, to) = bytes(of)?;
            return Some(vec![(from, to, 0)]);
        };
        let reads = |o: &&Operation| o.name == *reads && o.takes(of);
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

    // The digit that a text ends with, and what the text is worth.
    fn last<'a>(
        &self,
        op: &Operation,
        rows: &'a [(Vec<Shape>, Term)],
    ) -> Option<(&'a str, &'a Term)> {
        rows.iter().find_map(|(shape, value)| match &shape[..] {
            [Shape::Hole(text, None), Shape::Hole(digit, None)] if text == stem(&op.inputs[0]) => {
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
                    out.push((pieces(text, &op.label)?, value));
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
    fn extreme(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Bodies>, String> {
        let (label, name) = (&op.label, &op.name);
        let twice =
            |(i, ty): (usize, &TypeExpr)| !held(ty).is_empty() || op.inputs[..i].contains(ty);
        if self.root(&op.output) != &ty("Int") || op.inputs.iter().enumerate().any(twice) {
            return Ok(None);
        }
        let inputs: Vec<&str> = op.inputs.iter().map(stem).collect();
        let plain = |t: &Term| match t {
            Call(n, args) if n == name && args.len() == inputs.len() => inputs
                .iter()
                .all(|i| args.iter().any(|a| matches!(a, Name(n) if n == i))),
            _ => false,
        };
        let Some(rest) = self.laws.iter().position(|(l, _)| plain(l)) else {
            return Ok(None);
        };
        let (subject, me) = (&self.raw[rest].0, var(name));
        fn asked<'a>(e: &'a Expr, name: &str) -> Option<(&'a Expr, &'a [Expr])> {
            match e {
                Expr::MethodCall {
                    receiver,
                    method,
                    args,
                    ..
                } if method.name == name => Some((receiver, args)),
                _ => None,
            }
        }
        let (mut test, mut most) = (None, None);
        let (mut low, mut high) = (None, None);
        for (i, (l, _)) in self.raw.iter().enumerate() {
            if used[i] || !is_true(&self.laws[i].1) {
                continue;
            }
            let bound = |test: &str| match asked(l, test)? {
                (of, [end]) if *of == me => Some(end.clone()),
                _ => None,
            };
            let order = asked(l, "Or").and_then(|(no, args)| {
                let (not, _) = asked(no, "Not")?;
                let mut ways = ["Ge", "Le"].into_iter();
                let way = ways.find(|way| {
                    asked(args.first().unwrap_or(l), way)
                        .is_some_and(|(of, than)| of == subject && *than == [me.clone()])
                })?;
                Some((not, way == "Ge", i))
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
                put(&mut said, subject, &me);
                said != *l && test.replace((said, i)).is_some()
            };
            if slot {
                let law = &self.labels[i];
                return Err(format!("{label}: {law} says it a second time"));
            }
        }
        let Some((test, at)) = test else {
            return Ok(None);
        };
        let Some((than, greatest, order)) = most else {
            return Err(format!(
                "{label}: several {name} may obey these laws, none says which"
            ));
        };
        if *than != test {
            let law = &self.labels[order];
            return Err(format!("{label}: {law} is not about what {name} obeys"));
        }
        let (Some((low, from)), Some((high, to))) = (low, high) else {
            return Err(format!(
                "{label}: one law has to say the least {name}, one the greatest"
            ));
        };
        for i in [rest, at, order, from, to] {
            used[i] = true;
        }
        // What only rises crosses its limit once: halve the range.
        let limits = if greatest { ["Le", "Lt"] } else { ["Ge", "Gt"] };
        let limit = limits.iter().find_map(|limit| asked(&test, limit));
        let halves = limit.is_some_and(|(of, args)| {
            let still = |e: &Expr| Term::new(e).is_ok_and(|t| !t.mentions(name));
            let rises = Term::new(of).ok().and_then(|t| self.rise(&t, name));
            args.iter().all(still) && rises.is_some_and(|r| r.0 >= 0)
        });
        // `Root * Root <= Area` may be too large to compute, and `Root <=
        // Area / Root` never is.
        let divided = limit.filter(|(_, args)| greatest && !args.iter().any(|e| says(e, name)));
        let divided = divided.and_then(|(of, args)| {
            let is_natural = matches!(low, Expr::IntLit { value: 0.., .. });
            let mut factors = factors(of, &me).filter(|f| is_natural && f.len() > 1)?;
            let whole = match asked(&test, "Lt") {
                Some(_) => args[0].clone().by("Difference", 1),
                None => args[0].clone(),
            };
            let one = factors.remove(0);
            let left = factors
                .into_iter()
                .fold(whole, |left, f| left.with("Quotient", [f]));
            Some(one.with("Le", [left]))
        });
        let halves = halves || divided.is_some();
        let rest = || self.raw[rest].1.clone();
        let [at_name, found, high_name, low_name, past_name, tried] =
            ["At", "Found", "High", "Low", "Past", "Tried"].map(|part| format!("{name}{part}"));
        let given = |more: &[&String]| {
            let more = more.iter().map(|n| ty(n));
            op.inputs.iter().cloned().chain(more).collect::<Vec<_>>()
        };
        let handed = || op.inputs.iter().map(|i| var(stem(i)));
        let past = self.compared(&test, &given(&[name])).map(|law| {
            let mut spec = number::Spec {
                head: FunctionDef {
                    name: crate::syntax::core::ident(&past_name, NOWHERE),
                    params: crate::syntax::core::params(given(&[name]), NOWHERE),
                    return_ty: ty(&past_name),
                    ..op.head.clone()
                },
                label: label.clone(),
                op: number::Op {
                    name: past_name.clone(),
                    params: vec![],
                    law,
                    negative: true,
                },
                room: vec![],
            };
            let ends = match (&low, &high) {
                (Expr::IntLit { value: low, .. }, Expr::IntLit { value: high, .. }) => {
                    (*low, *high)
                }
                _ => (i64::MIN, i64::MAX),
            };
            let range = |of: &str| match of == name {
                true => ends,
                false => (i64::MIN, i64::MAX),
            };
            let params = given(&[name]);
            spec.op.params = params.iter().map(|ty| self.param(ty, &range)).collect();
            self.asked.borrow_mut().push(spec);
        });
        let holds = |at: &str| {
            if past.is_some() {
                return var(at).to(name).with(&past_name, handed()).to("Not");
            }
            let mut e = test.clone();
            put(&mut e, &me, &var(at));
            e
        };
        let end = if greatest { &high_name } else { &low_name };
        let types = [&at_name, &found, &high_name, &low_name];
        let mut heads: Bodies = types.map(|t| named(t, ty(name))).into();
        if past.is_some() {
            heads.push(named(&past_name, ty("Bool")));
        }
        let again = |low: Expr, high: Expr| {
            let given = handed().chain([high.to(&high_name)]);
            low.to(&low_name).with(&found, given)
        };
        let [at, high_var, low_var] = [&at_name, &high_name, &low_name].map(|n| var(n));
        let over = low_var.clone().with("Gt", [high_var.clone()]);
        heads.push(op.body(again(low, high)));
        if !halves {
            let (l, h) = match greatest {
                true => (low_var, high_var.by("Difference", 1)),
                false => (low_var.by("Sum", 1), high_var),
            };
            let one = holds(end).choosing(again(l, h), var(end));
            heads.push(passage(
                given(&[&high_name, &low_name]),
                ty(&found),
                over.choosing(one, rest()),
            ));
            return Ok(Some(heads));
        }
        let span = high_var.clone().with("Difference", [low_var.clone()]);
        let (step, yes, no) = match greatest {
            true => (
                span.by("Sum", 1).by("Quotient", 2),
                again(at.clone(), high_var.clone()),
                again(low_var.clone(), at.by("Difference", 1)),
            ),
            false => (
                span.by("Quotient", 2),
                again(low_var.clone(), at.clone()),
                again(at.by("Sum", 1), high_var.clone()),
            ),
        };
        let one = holds(&low_name).choosing(rest(), low_var.clone());
        let half = low_var.clone().with("Sum", [step]).to(&at_name);
        let half = half.with(&tried, handed().chain([high_var.clone(), low_var.clone()]));
        let apart = low_var.with("Lt", [high_var]);
        heads.extend([
            named(&tried, ty(name)),
            passage(
                given(&[&high_name, &low_name]),
                ty(&found),
                apart.choosing(over.choosing(one, rest()), half),
            ),
            passage(
                given(&[&at_name, &high_name, &low_name]),
                ty(&tried),
                match divided {
                    Some(mut holds) => {
                        put(&mut holds, &me, &var(&at_name));
                        holds
                    }
                    None => holds(&at_name),
                }
                .choosing(no, yes),
            ),
        ]);
        Ok(Some(heads))
    }

    // What `P(1)` and `P(-1)` are, when laws say that `P(a + b)` is
    // `P(a) * P(b)` and `P(0)` is 1, and the laws that say so.
    #[allow(clippy::type_complexity)]
    fn power(&self, op: &Operation) -> Option<(Expr, Option<Expr>, Vec<usize>)> {
        let [of] = &op.inputs[..] else { return None };
        if stem(self.root(of)) != "Int" || op.output != ty(&op.name) {
            return None;
        }
        let of = stem(of);
        let power = |t: Term| call(&op.name, [t]);
        let part = |i: &str| Field(Box::new(Name(of.into())), i.into());
        let sum = call(of, [call("Sum", [part("1"), part("2")])]);
        let both = call("Product", [power(part("1")), power(part("2"))]);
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
            let i = find(call(of, [t]))?;
            let value = bare(&self.laws[i].1).expr();
            Some((worth(&value)?, value, i))
        };
        let (none, _, zero) = value(Number(0))?;
        let (once, one, first) = value(Number(1))?;
        let back = value(call("Difference", [Number(0), Number(1)]));
        let mut used = vec![at, zero, first];
        if none != 1.0 {
            return None;
        }
        let back = match back {
            Some((n, back, i)) if n * once == 1.0 => {
                used.push(i);
                Some(back)
            }
            Some(_) => return None,
            None => None,
        };
        Some((one, back, used))
    }

    // Half of the way twice, and one more if the way is odd.
    fn powered(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Bodies>, String> {
        let Some((one, back, laws)) = self.power(op) else {
            return Ok(None);
        };
        let (label, name, of) = (&op.label, &op.name, stem(&op.inputs[0]));
        let least = |l: &Term| match l {
            Call(test, args) => {
                test == "Ge" && matches!(&args[..], [Name(n), Number(0..)] if n == of)
            }
            _ => false,
        };
        match (&back, self.laws.iter().position(|(l, _)| least(l))) {
            (Some(_), _) => {}
            (None, Some(i)) => used[i] = true,
            (None, None) => return Err(format!("{label}: no law says what a negative {of} gives")),
        }
        laws.iter().for_each(|&i| used[i] = true);
        let (half, whole) = (format!("{name}Half"), format!("{name}Whole"));
        let twice = || var(&half).with("Product", [var(&half)]);
        let more = |by: Expr| twice().with("Product", [by]).to(&whole);
        let start = match one {
            Expr::FloatLit { span, .. } => Expr::FloatLit { value: 1.0, span },
            _ => int(1),
        };
        let mut odd = vec![arm_at(0, twice().to(&whole))];
        odd.extend(match back {
            Some(back) => vec![arm_at(1, more(one)), arm(ty("Int"), more(back))],
            None => vec![arm(ty("Int"), more(one))],
        });
        let halfway = var(of).by("Quotient", 2).to(of).to(name).to(&half);
        let body = var(of).told(vec![
            arm_at(0, start.to(name)),
            arm(ty("Int"), halfway.with(&whole, [var(of)]).to(name)),
        ]);
        Ok(Some(vec![
            named(&half, ty(name)),
            named(&whole, ty(name)),
            op.body(body),
            passage(
                vec![ty(of), ty(&half)],
                ty(&whole),
                var(of).by("Remainder", 2).told(odd),
            ),
        ]))
    }

    // When a law compares what lists are worth, the values may not fit an
    // Int: the operations on lists have to tell. What is negative when it
    // does not hold.
    fn compared(&self, test: &Expr, inputs: &[TypeExpr]) -> Option<Poly> {
        let Call(way, sides) = Term::new(test).ok()? else {
            return None;
        };
        let [x, y] = &sides[..] else { return None };
        let inputs: Vec<_> = inputs.iter().map(|i| Name(stem(i).into())).collect();
        let sums = |v: &Operation| {
            let list = matches!(&v.inputs[..], [i] if self.is_digits(i));
            let sides = (self.sum(x, v, &inputs)?, self.sum(y, v, &inputs)?);
            (list && (x.mentions(&v.name) || y.mentions(&v.name))).then_some(sides)
        };
        let (x, y) = self.ops.iter().find_map(sums)?;
        match &way[..] {
            "Le" => Some(number::plus(&y, &x, -1)),
            "Ge" => Some(number::plus(&x, &y, -1)),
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
                if self.types.contains_key(op) && self.kind(op) == "Int" && {
                    let takes = |o: &Operation| {
                        let first = o.inputs.first();
                        o.name == *op && first.is_some_and(|i| stem(self.root(i)) == "Int")
                    };
                    !self.ops.iter().any(takes)
                } =>
            {
                Some((a, b))
            }
            // A power of 1 or more; past the largest Float it stays there.
            (_, []) if self.kind(op) == "Float" && a >= 0 => {
                let power = self.ops.iter().find(|o| o.name == *op)?;
                let (one, _, _) = self.power(power)?;
                (worth(&one)? >= 1.0).then_some((0, i64::MAX))
            }
            // No list is worth less than 0.
            ("Product", [Call(value, of)]) if a >= 0 && !args[1].mentions(name) => {
                let list = |of: &TypeExpr| self.is_digits(of);
                let worth = |v: &Operation| v.name == *value && v.inputs.iter().all(list);
                let whole = matches!(&of[..], [Name(n)] if list(&ty(n)));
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

    // An operation on lists or numbers, by its own laws.
    fn alone(&self, op: &Operation, used: &mut [bool]) -> Result<Bodies, String> {
        let known = |ty: &&TypeExpr| {
            let ty = stem(ty);
            self.generics.iter().any(|g| g == ty)
                || self.types.contains_key(ty)
                || ["Bool", "Float", "Int", "List", "Option", "String"].contains(&ty)
        };
        if let Some(input) = op.inputs.iter().find(|i| !known(i)) {
            return Err(format!(
                "{}: a law speaks of values and {} is not one of this file, an effect needs a body",
                op.label,
                stem(input)
            ));
        }
        // Without a variable, only what an empty input gives is a law.
        let mine = |n: &str, args: &[Term]| *n == op.name && args.len() == op.inputs.len();
        let empty = |t: &Term| match t {
            Call(n, args) if *n == op.name => match args.first() {
                Some(Call(n, all)) => n == "List" && all.is_empty(),
                Some(Literal(Expr::StringLit { value, .. })) => value.is_empty(),
                _ => false,
            },
            _ => false,
        };
        let laws = self.laws.iter().enumerate();
        let laws = laws.filter(|(i, (l, r))| !used[*i] && (l.open() || r.open() || empty(l)));
        let laws = laws.filter(|(_, (l, _))| match l {
            Call(n, args) if *n == op.name => mine(n, args),
            Call(_, args) => args.first().is_some_and(|a| {
                matches!(a, Call(n, args) if mine(n, args)) || *a == Name(op.name.clone())
            }),
            _ => false,
        });
        let (at, laws): (Vec<_>, Vec<_>) = laws.unzip();
        at.into_iter().for_each(|i| used[i] = true);
        if laws.is_empty() {
            return Err(format!("{}: no law says what it gives", op.label));
        }
        let list = op.inputs.iter().any(|i| stem(i) == "List");
        let output = stem(self.root(&op.output));
        if list && op.inputs.len() == 1 && !op.ordered.is_empty() {
            return self.sorted(op, &laws);
        }
        if list && output == "List" {
            return self.folded(op, &laws);
        }
        if output == "Bool" && op.inputs.len() == 2 {
            return self.located(op, &laws);
        }
        if op.takes("String") && op.output == of("Option", vec![ty(&op.name)]) {
            return self.inverted(op, &laws);
        }
        if op.takes("String") || list && op.inputs.len() == 1 {
            return self.spelled(op, &laws);
        }
        Err(format!("{}: no solver reads these laws", op.label))
    }

    // Int => Option<Percent>, with what every Percent satisfies: `Percent ->
    // Le(100) = True()`. `Int -> Percent = … -> Err` is what the others give.
    fn bounded(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Item>, String> {
        let about =
            |t: &Term| matches!(t, Call(_, args) if args.first() == Some(&Name(op.name.clone())));
        let tests = |i: &usize| !used[*i] && about(&self.laws[*i].0);
        let tests: Vec<_> = (0..used.len()).filter(tests).collect();
        let laws: Vec<_> = tests.iter().map(|i| &self.laws[*i]).collect();
        let [input] = &op.inputs[..] else {
            return Ok(None);
        };
        if op.wrapped().is_none() || laws.is_empty() {
            return Ok(None);
        }
        let held = match stem(input) {
            "Float" => self.measured(op, &laws)?,
            "Int" => self.refined(op, &laws)?,
            _ => return Ok(None),
        };
        let any = var(stem(input));
        let of = |(l, _): &(Expr, Expr)| argument(l, &op.name) == Some(&any);
        let others = self.raw.iter().position(of);
        tests.into_iter().chain(others).for_each(|i| used[i] = true);
        kept(op, held, others.map(|i| self.raw[i].1.clone())).map(Some)
    }

    fn refined(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Vec<Expr>, String> {
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        let mut never = Vec::new();
        for (l, r) in laws {
            let law = self.law(l, r);
            if let Some((test, n, false)) = bound(l, r, &op.name) {
                if test == "Eq" {
                    never.push(var("Int").by("Eq", n).to("Not"));
                    continue;
                }
            }
            let none = || format!("{}: no Int satisfies {law}", op.label);
            match bound(l, r, &op.name) {
                Some((test, n, true)) => match &test[..] {
                    "Ge" => low = low.max(n),
                    "Gt" => low = low.max(n.checked_add(1).ok_or_else(none)?),
                    "Le" => high = high.min(n),
                    "Lt" => high = high.min(n.checked_sub(1).ok_or_else(none)?),
                    _ => return Err(format!("{}: cannot use {law}", op.label)),
                },
                _ => return Err(format!("{}: cannot use {law}", op.label)),
            }
        }
        if low > high {
            return Err(format!(
                "{}: the laws contradict each other, no {} exists",
                op.label, op.name
            ));
        }
        let tests = [("Ge", low, i64::MIN), ("Le", high, i64::MAX)];
        let tests = tests.iter().filter(|(_, n, open)| n != open);
        let tests = tests.map(|(test, n, _)| var("Int").by(test, *n));
        Ok(tests.chain(never).collect())
    }

    // The same over floats. Every comparison with NaN is false, so a law
    // that must hold keeps NaN out.
    fn measured(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Vec<Expr>, String> {
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut tests = Vec::new();
        for (l, r) in laws {
            let wrong = || format!("{}: cannot use {}", op.label, self.law(l, r));
            let (Call(test, args), true) = (l, is_true(r)) else {
                return Err(wrong());
            };
            let [subject, Literal(end @ Expr::FloatLit { value, .. })] = &args[..] else {
                return Err(wrong());
            };
            match &test[..] {
                _ if *subject != Name(op.name.clone()) => return Err(wrong()),
                "Ge" => low = low.max(*value),
                "Le" => high = high.min(*value),
                _ => return Err(wrong()),
            }
            tests.push(var("Float").with(test, [end.clone()]));
        }
        if low > high {
            return Err(format!(
                "{}: the laws contradict each other, no {} exists",
                op.label, op.name
            ));
        }
        Ok(tests)
    }

    // Where a text holds another: `any -> Joined(it) -> … = True()`. The
    // answer is False for a text that no choice of the others gives.
    fn located(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Bodies, String> {
        let [(l, r)] = laws else {
            return Err(format!("{}: one law has to say when it is True", op.label));
        };
        let wrong = || format!("{}: cannot use {}", op.label, self.law(l, r));
        let (Call(_, args), true) = (l, is_true(r)) else {
            return Err(wrong());
        };
        let [whole, held] = &args[..] else {
            return Err(wrong());
        };
        if op.inputs.iter().any(|i| stem(self.root(i)) != "String") {
            return Err(wrong());
        }
        // The text and the one it holds, by the names of the inputs.
        let subjects = op.subjects();
        let twice = op.inputs[0] == op.inputs[1];
        let held_at = subjects.iter().position(|s| *s == held.expr());
        let (text, part) = match held_at {
            Some(0) if !twice => (&subjects[1], &subjects[0]),
            Some(1) if !twice => (&subjects[0], &subjects[1]),
            _ if twice => (&subjects[0], &subjects[1]),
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
        let name = &op.name;
        let length = |of: &Expr| of.clone().to("Length");
        let room = |from: Expr| {
            let end = from.clone().with("Sum", [length(part)]).by("Difference", 1);
            let there = text
                .clone()
                .with("Substring", [from.to("From"), end.to("To")]);
            there.with("Eq", [part.clone()])
        };
        let fits = |body: Expr| {
            let long = length(part).with("Gt", [length(text)]);
            Ok(vec![op.body(long.choosing(body, make("False", [])))])
        };
        match known[..] {
            [true, false] => fits(room(int(1))),
            [false, true] => {
                let from = length(text).with("Difference", [length(part)]);
                fits(room(from.by("Sum", 1)))
            }
            [false, true, false] => {
                let (start, found) = (format!("{name}Start"), format!("{name}Found"));
                let next = |from: Expr| {
                    let given = [text.clone(), part.clone()];
                    from.to(&start).with(&found, given)
                };
                let past = var(&start).with("Sum", [length(part)]).by("Difference", 1);
                let past = past.with("Gt", [length(text)]);
                let on = next(var(&start).by("Sum", 1));
                let here = room(var(&start)).choosing(on, make("True", []));
                let inputs = [ty(&start)].into_iter().chain(together(&op.inputs));
                Ok(vec![
                    named(&found, ty(name)),
                    named(&start, ty("Int")),
                    op.body(next(int(1))),
                    passage(
                        inputs.collect(),
                        ty(&found),
                        past.choosing(here, make("False", [])),
                    ),
                ])
            }
            _ => Err(wrong()),
        }
    }

    // `X -> String -> X = Some(X)`: reading is the inverse of writing, and
    // a text nobody writes reads as None.
    fn inverted(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Bodies, String> {
        let (label, name) = (&op.label, &op.name);
        let me = Name(name.clone());
        let written = call("String", [me.clone()]);
        let [(l, r)] = laws else {
            return Err(format!("{label}: one law has to say how it is written"));
        };
        if *l != call(name, [written]) || *r != call("Some", [me.clone()]) {
            return Err(format!("{label}: cannot use {}", self.law(l, r)));
        }
        let unknown = format!("{label}: unknown {name}");
        let body = self.body(name).ok_or(unknown)?;
        let subject = [(var(name), self.variants(&ty(name)))];
        let rows = self.raw.iter();
        let rows = rows.filter_map(|(l, r)| Some((row(l, r, "String", &subject)?.0.remove(0), r)));
        let rows = rows.collect::<Vec<_>>();
        let none = || make("None", []);
        // A union of tags: each text gives back the one that writes it.
        if !rows.is_empty() && rows.iter().all(|(tag, _)| tag.is_some()) {
            let mut arms = BTreeMap::new();
            for (tag, text) in &rows {
                let tag = tag.as_ref().unwrap();
                let Expr::StringLit { value, .. } = text else {
                    return Err(format!("{label}: {tag} is not written as a fixed text"));
                };
                if let Some(other) = arms.insert(value, tag) {
                    return Err(format!(
                        "{label}: {other} and {tag} are both written {value:?}, which one to read is not said"
                    ));
                }
            }
            let arms = arms.into_iter();
            let mut arms: Vec<_> = arms
                .map(|(text, tag)| arm_of(text, make(tag, []).to("Some")))
                .collect();
            arms.push(arm(ty("String"), none()));
            return Ok(vec![op.body(var("String").told(arms))]);
        }
        let [(None, Expr::FormatLit { parts, .. })] = &rows[..] else {
            return Err(format!(
                "{label}: no text with holes says how {name} is written"
            ));
        };
        let product = self.fields(name).map(<[TypeExpr]>::len);
        let read = |field: &str| format!("{name}{field}Read");
        let (mut text, mut fields): (Form, Vec<(String, String)>) = Default::default();
        for part in parts {
            match part {
                LitPart::Static(fixed) => text.extend(grammar::fixed(fixed.as_bytes())),
                LitPart::Interp(hole) => {
                    let field = match Term::new(hole)? {
                        Field(of, f) if product.is_some() && *of == me => f,
                        Call(to, of)
                            if product.is_none()
                                && of[..] == [me.clone()]
                                && ty(&to) == *self.root(body) =>
                        {
                            name.clone()
                        }
                        _ => return Err(format!("{label}: nothing reads back what a hole says")),
                    };
                    if fields.iter().any(|(f, _)| *f == field) {
                        return Err(format!("{label}: {field} is written twice"));
                    }
                    text.push(grammar::Piece::Keep(read(&field)));
                    let root = self.kind(&field).to_string();
                    fields.push((field, root));
                }
            }
        }
        if fields.len() != product.unwrap_or(1) {
            return Err(format!(
                "{label}: the text does not say every part of {name}"
            ));
        }
        let [refused, whole, texts] = ["Refused", "Read", "Texts"].map(|p| format!("{name}{p}"));
        let text_of = |field: &str| format!("{name}{field}Text");
        let value_of = |field: &str| format!("{name}{field}Value");
        let mut out: Bodies = Vec::new();
        for (field, _) in &fields {
            out.push(named(&text_of(field), ty("String")));
        }
        let all = fields.iter().map(|(f, _)| ty(&text_of(f))).collect();
        out.push(named(&texts, crate::made::parts(all)));
        let mut spec = Vec::new();
        let fail = Some((Said::Fixed(""), Said::Fixed("")));
        for (field, root) in &fields {
            use grammar::Piece::{Maybe, Star};
            let digits = |from: u8| vec![any(from..=b'9'), Star(vec![any(b'0'..=b'9')])];
            let shape = match &root[..] {
                "Int" => {
                    let minus = vec![Maybe(fixed(b"-"))];
                    either(vec![fixed(b"0"), [minus, digits(b'1')].concat()])
                }
                "String" => vec![Star(vec![any(0..=255)])],
                _ => return Err(format!("{label}: nothing reads a {field} back")),
            };
            spec.push(Rule {
                name: read(field),
                way: Way::Ahead,
                text: shape,
                fail,
            });
        }
        let kept = match product {
            Some(_) => fields.iter().map(|(f, _)| text_of(f)).collect(),
            None => vec![],
        };
        spec.push(Rule {
            name: whole.clone(),
            way: Way::Whole(Some(Kept {
                error: refused.clone(),
                entry: texts.clone(),
                fields: kept,
            })),
            text,
            fail,
        });
        out.extend(
            grammar::derive(spec)
                .map_err(|e| format!("{label}: two values may be written alike ({e})"))?,
        );
        // Built back, it has to write the same text.
        let value = |(field, root): &(String, String)| {
            let text = match product {
                Some(_) => var(&texts).part(&text_of(field)),
                None => var(&texts).to(&text_of(field)),
            };
            match &root[..] {
                "Int" => text.to(&value_of(field)).to(field),
                _ => text.to("String").to(field),
            }
        };
        let names = || fields.iter().map(|(f, _)| var(f)).collect::<Vec<_>>();
        let (built, checked) = (format!("{name}Built"), format!("{name}Checked"));
        let own = match product {
            Some(_) => pipe(name, names()),
            None => var(name),
        };
        let given = pipe(&built, fields.iter().map(value).collect());
        let given = given.with(&checked, [var("String")]);
        // What is no Int is not written back as it was.
        for (field, _) in fields.iter().filter(|(_, root)| root == "Int") {
            let (text, value) = (text_of(field), value_of(field));
            let number = var(&text).to("String").to("Int");
            out.push(named(&value, ty("Int")));
            out.push(passage(
                vec![ty(&text)],
                ty(&value),
                number.reading("MalformedInt", "Int", int(0), var("Int")),
            ));
        }
        let back = match product {
            Some(_) => var(&built),
            None => var(&built).to(name),
        };
        let same = back.to("String").with("Eq", [var("String")]);
        let some = given.clone();
        let first = var(&whole).to("First").holding(ty(&texts), none(), some);
        out.extend([
            named(&built, ty(name)),
            named(&checked, ty(name)),
            passage(fields.iter().map(|(f, _)| ty(f)).collect(), ty(&built), own),
            passage(
                vec![ty(&built), ty("String")],
                of("Option", vec![ty(&checked)]),
                same.choosing(none(), var(&built).to(&checked).to("Some")),
            ),
            op.body(
                var("String")
                    .to(&whole)
                    .reading(&refused, &whole, none(), first),
            ),
        ]);
        Ok(out)
    }

    // `X -> W -> X = Some(X)`, where a text W is written by cases: what
    // each variant is written as is read back. A hole may be measured by
    // one before it, `{X -> Length}`, and then holds any text, or that many
    // values one after the other. Of a text that is only the beginning of
    // one, `X -> W -> Substring(From(1) * Int -> To) -> W -> X` may say more
    // than of the others, `W -> X`.
    fn reread(&self, op: &Operation, used: &mut [bool]) -> Result<Option<Bodies>, String> {
        let (label, name) = (&op.label, &op.name);
        let ([writing], Some(some)) = (&op.inputs[..], op.wrapped()) else {
            return Ok(None);
        };
        let variants = self.variants(&ty(name));
        let writing = stem(writing);
        if variants.is_empty() || self.kind(writing) != "String" || writing == "String" {
            return Ok(None);
        }
        let me = Name(name.clone());
        let written = call(writing, [me.clone()]);
        let whole = call(some, [me]);
        let part = [
            written.clone(),
            call("From", [Number(1)]),
            call("To", [Name("Int".into())]),
        ];
        let start = call(name, [call(writing, [call("Substring", part)])]);
        let find = |said: Term| self.laws.iter().rposition(|(l, _)| *l == said);
        let law = find(call(name, [written.clone()])).filter(|&at| self.laws[at].1 == whole);
        let Some(law) = law else { return Ok(None) };
        used[law] = true;
        let wrong = |why: String| format!("{label}: {why}");
        let broken = match (find(call(name, [Name(writing.into())])), some) {
            (Some(at), _) => {
                used[at] = true;
                self.raw[at].1.clone()
            }
            (None, "Some") => make("None", []),
            _ => return Err(wrong(format!("no law speaks of any other {writing}"))),
        };
        let broken = || broken.clone();
        let unfinished = match find(start) {
            None => broken(),
            Some(at) => {
                used[at] = true;
                let begun = beginning(&self.raw[at].1, &written, &whole);
                begun.ok_or(wrong(format!(
                    "the beginning of a {writing} is told by its length"
                )))?
            }
        };
        let (shapes, _) = self.shapes(&mut vec![false; used.len()])?;
        let subject = [(var(name), variants)];
        let output = |to: &str| {
            let error = held(&op.output)[1..].iter().cloned();
            of(
                stem(&op.output),
                [ty(to)].into_iter().chain(error).collect(),
            )
        };
        let (mut spec, mut heads, mut starts) = (Vec::new(), Vec::new(), Vec::new());
        let step = |name: String, text: Form| Rule {
            name,
            way: Way::Ahead,
            text,
            fail: Some((Said::Fixed("unfinished"), Said::Fixed(""))),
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
        let [at, begun, from, held_name, lost, missed, size, told, why, all] = [
            "At", "Begun", "From", "Held", "Lost", "Missed", "Size", "Told", "Why", "Whole",
        ]
        .map(|part| format!("{name}{part}"));
        let string = || var("String");
        let here = || var(&at);
        let reached = || var("ParsePos").part("Int").to(&at);
        let failed = || var("ParseFail").part("String").to(&why).to(&lost);
        let done = |value: Expr, at: Expr| value.to(name).with(&told, [at]).to(some);
        for (i, (tag, text)) in rows.iter().enumerate() {
            let tag = tag
                .as_ref()
                .ok_or(wrong("a text is of no one variant".into()))?;
            let row = self.measured_text(tag, text, writing, op, &shapes);
            let row = row.map_err(wrong)?;
            let fixed = |all: &[u8]| all.iter().map(|b| Shape::Byte(*b)).collect::<Vec<_>>();
            let taken = row.held.iter().cloned().map(Shape::As).collect();
            let start = [fixed(&row.before), taken, fixed(&row.after)].concat();
            if start.is_empty() {
                return Err(wrong(format!("{tag} is written as nothing")));
            }
            let nth = |part: &str| format!("{name}{part}{}", i + 1);
            spec.push(step(nth("Start"), shapes.sequence(&start)?));
            starts.push(start);
            // A passage of its own, to a value and where it ends.
            let mut tell = |part: &str, inputs: Vec<TypeExpr>, body: Expr| {
                heads.push(named(&nth(part), ty(&told)));
                heads.push(passage(inputs, output(&nth(part)), body));
            };
            let rest = match i + 1 < rows.len() {
                true => format!("{name}Try{}", i + 2),
                false => missed.clone(),
            };
            let got = var("Int")
                .to(&from)
                .with(&nth("Got"), [reached(), string()]);
            tell(
                "Try",
                vec![ty("Int"), ty("String")],
                var("Int")
                    .with(&nth("Start"), [string()])
                    .stepping(var("Int").with(&rest, [string()]), got),
            );
            let first = var(&from).by("Sum", row.before.len() as i64);
            let last = here().by("Difference", row.after.len() as i64 + 1);
            let part = string().with("Substring", [first.to("From"), last.to("To")]);
            let number = |part: Expr, then: Expr| {
                let int = part.to("Int");
                int.reading("MalformedInt", "Int", broken(), then)
            };
            let got = match &row.kind {
                Kind::Fixed => done(make(tag, []), here()),
                Kind::Number => number(part, done(var("Int").to(tag), here())),
                Kind::Text(of) => {
                    let value = match of == tag {
                        true => var(of),
                        false => var(of).to(tag),
                    };
                    let made = self.ops.iter().find(|o| o.name == *of);
                    let error = made.and_then(Operation::error);
                    let (part, value) = (part.to(of), done(value, here()));
                    match error {
                        Some(error) => part.reading(error, of, broken(), value),
                        None => part.holding(ty(of), broken(), value),
                    }
                }
                Kind::Measured(_) => {
                    let body = var("Int").to(&size);
                    let body = body.with(&nth("Body"), [here(), string()]);
                    number(part, body)
                }
            };
            tell("Got", vec![ty(&from), ty(&at), ty("String")], got);
            let Kind::Measured(end) = &row.kind else {
                continue;
            };
            // What follows the measured part, then the value.
            let list = self.kind(tag) == "List";
            let (given, value, after) = match list {
                true => (&held_name, var(&held_name).to(tag), here().by("Sum", 0)),
                false => {
                    let after = here().with("Sum", [var(&size)]);
                    let last = after.clone().by("Difference", 1);
                    let part = [here().to("From"), last.to("To")];
                    (&size, string().with("Substring", part).to(tag), after)
                }
            };
            let after = match (end.is_empty(), list) {
                (true, true) => done(value, here()),
                (true, false) => done(value, after.to(&at)),
                (false, _) => {
                    spec.push(step(nth("End"), grammar::fixed(end)));
                    let end = after.with(&nth("End"), [string()]);
                    end.stepping(failed(), done(value, reached()))
                }
            };
            tell("Closed", vec![ty(&at), ty(given), ty("String")], after);
            let closed = here().with(&nth("Closed"), [var(given), string()]);
            let sized = vec![ty(&at), ty(&size), ty("String")];
            if !list {
                let left = string().to("Length").with("Difference", [here()]);
                let short = left.by("Sum", 1).with("Lt", [var(&size)]);
                tell("Body", sized, short.choosing(closed, unfinished.clone()));
                continue;
            }
            let none = make("List", []).to(&held_name);
            let each = here().with(&nth("Each"), [none, var(&size), string()]);
            tell("Body", sized, each);
            let entry = here().by("Sum", 0).with(&format!("{name}Try1"), [string()]);
            let next = [var(&held_name), var(&size), string()];
            let next = entry.climbing().with(&nth("Next"), next);
            tell(
                "Each",
                vec![ty(&at), ty(&held_name), ty(&size), ty("String")],
                var(&size).by("Eq", 0).choosing(next, closed),
            );
            let more = var(&held_name).with("Append", [var(&told).part(name)]);
            let less = var(&size).by("Difference", 1).to(&size);
            let again = [more.to(&held_name), less, string()];
            tell(
                "Next",
                vec![ty(&held_name), ty(&size), ty(&told), ty("String")],
                var(&told).part(&at).with(&nth("Each"), again),
            );
        }
        let any_start = shapes.choice(starts)?;
        spec.push(step(begun.clone(), any_start.clone()));
        // Where one ends has to be known without what follows it.
        let apart = Rule {
            name: format!("{name}Apart"),
            way: Way::Whole(None),
            text: [any_start, vec![any(0..=255)]].concat(),
            fail: Some((Said::Fixed(""), Said::Fixed(""))),
        };
        let derived = |spec: Vec<Rule>| {
            let found = grammar::derive(spec);
            found.map_err(|e| wrong(format!("two values may be written alike ({e})")))
        };
        derived([spec.clone(), vec![apart]].concat())?;
        let mut out = derived(spec)?;
        out.extend(heads);
        let text = || var(writing).to("String");
        let try_all = int(1).with(&format!("{name}Try1"), [text()]).climbing();
        let past = var(&told).part(&at).with("Gt", [var("Int")]);
        out.extend([
            named(&at, ty("Int")),
            named(&from, ty("Int")),
            named(&held_name, of("List", vec![ty(name)])),
            named(&size, ty("Int")),
            named(&told, parts(vec![ty(name), ty(&at)])),
            named(&why, ty("String")),
            named(&lost, ty(&told)),
            passage(
                vec![ty(&why)],
                output(&lost),
                var(&why).to("String").told(vec![
                    arm_of("unfinished", unfinished),
                    arm(ty("String"), broken()),
                ]),
            ),
            named(&missed, ty(&told)),
            passage(
                vec![ty("Int"), ty("String")],
                output(&missed),
                var("Int")
                    .with(&begun, [string()])
                    .stepping(failed(), broken()),
            ),
            named(&all, ty(name)),
            op.body(try_all.with(&all, [var(writing).to("Length")])),
            passage(
                vec![ty(&told), ty("Int")],
                output(&all),
                past.choosing(broken(), var(&told).part(name).to(some)),
            ),
        ]);
        Ok(Some(out))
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
        let mut row = Written {
            before: vec![],
            held: None,
            after: vec![],
            kind: Kind::Fixed,
        };
        let parts = match text {
            Expr::StringLit { value, .. } => {
                row.before.extend(value.bytes());
                return match self.kind(tag) == "Unit" {
                    true => Ok(row),
                    false => Err(format!("the text does not say what {tag} holds")),
                };
            }
            Expr::FormatLit { parts, .. } => parts,
            _ => return Err(format!("{tag} is written as no text")),
        };
        let me = Name(tag.to_string());
        let mut sized = false;
        for part in parts {
            let hole = match part {
                LitPart::Static(fixed) => {
                    match (&mut row.kind, &row.held) {
                        (Kind::Measured(end), _) => end.extend(fixed.bytes()),
                        (_, None) => row.before.extend(fixed.bytes()),
                        _ => row.after.extend(fixed.bytes()),
                    }
                    continue;
                }
                LitPart::Interp(hole) => Term::new(hole)?,
            };
            let root = self.kind(tag);
            let itself = hole == me || hole == call("String", [me.clone()]);
            if hole == call("Length", [me.clone()]) && row.held.is_none() {
                row.held = Some(decimal(false));
                sized = true;
            } else if sized && matches!(row.kind, Kind::Fixed) {
                let entries = *self.root(&ty(tag)) == of("List", vec![ty(&op.name)]);
                match &hole {
                    _ if itself && root == "String" => {
                        let refuses = |o: &Operation| o.name == tag && o.wrapped().is_some();
                        if self.ops.iter().any(refuses) {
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
                row.held = Some(decimal(true));
                row.kind = Kind::Number;
            } else if itself && row.held.is_none() && root == "String" {
                let mut of = tag;
                while !shapes.texts.contains_key(of) {
                    of = match self.body(of).map(stem) {
                        Some(next) if next != "String" => next,
                        _ => return Err(format!("nothing says where the text of {tag} ends")),
                    };
                }
                row.held = Some(shapes.inlined(of, &mut vec![])?);
                row.kind = Kind::Text(of.to_string());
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
        let of = |t: Term| call(each, [t]);
        let half = |i: &str| Field(Box::new(Name("List".into())), i.into());
        let me = Name(name.into());
        let one = (of(call("List", [me.clone()])), call(writing, [me]));
        let both = (
            of(call("Joined", [half("1"), half("2")])),
            call("Joined", [of(half("1")), of(half("2"))]),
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
    fn spelled(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Bodies, String> {
        let (label, name) = (&op.label, &op.name);
        let input = &op.inputs[0];
        let (whole, entry, at) = match held(input) {
            [entry] => ("List", entry.clone(), "At"),
            _ => ("String", ty("Byte"), "ByteAt"),
        };
        let half = |n: &str| call(name, [Field(Box::new(Name(whole.into())), n.into())]);
        let span = format!("{name}Span");
        let (mut none, mut unit, mut both) = (None, None, None);
        let (mut empty, mut by) = (None, None);
        for (l, r) in laws {
            let law = self.law(l, r);
            let wrong = || format!("{label}: cannot use {law}");
            let Call(_, args) = l else {
                return Err(wrong());
            };
            let (slot, image) = match &args[0] {
                nothing if !r.open() && is_empty(nothing) => {
                    empty = Some((law, r));
                    (&mut none, r.expr())
                }
                Call(n, a) if n == whole && a[..] == [Name(stem(&entry).into())] => {
                    if r.mentions(name) || r.mentions(whole) {
                        return Err(wrong());
                    }
                    (&mut unit, r.expr())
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
                    let (one, two) = (half("1"), half("2"));
                    let numbered = |t: &Term| match t {
                        Field(_, n) => Some(half(n)),
                        _ => None,
                    };
                    let said = a.iter().map(numbered).collect::<Option<Vec<_>>>();
                    let forwards = match said {
                        Some(said) if said == [one.clone(), two.clone()] => true,
                        Some(said) if said == [two.clone(), one.clone()] => false,
                        _ => return Err(wrong()),
                    };
                    let forwards = match &halves[..] {
                        [a, b] if *a == one && *b == two => forwards,
                        [a, b] if *a == two && *b == one => !forwards,
                        _ => return Err(wrong()),
                    };
                    let middle = || var("From").with("Sum", [var("To")]).by("Quotient", 2);
                    let first = var("From").with(&span, [middle().to("To"), var(whole)]);
                    let after = middle().by("Sum", 1).to("From");
                    let last = after.with(&span, [var(whole), var("To")]);
                    let (a, b) = if forwards {
                        (first, last)
                    } else {
                        (last, first)
                    };
                    by = wrap.is_none().then_some(&j[..]);
                    let image = a.with(j, [b]);
                    (&mut both, wrap.iter().fold(image, |image, w| image.to(w)))
                }
                _ => return Err(wrong()),
            };
            if slot.as_ref().is_some_and(|old| *old != image) {
                return Err(format!("{label}: {law} contradicts another law"));
            }
            *slot = Some(image);
        }
        // Joined to nothing, a text is still itself.
        if let (Some((law, r)), Some(by)) = (empty, by) {
            let mut said = r;
            while let Call(_, a) = said {
                let [inner] = &a[..] else { break };
                said = inner;
            }
            let same = match by {
                "And" => is_true(said),
                "Joined" => is_empty(said),
                "Or" => *said == call("False", []),
                "Product" => worth(&said.expr()) == Some(1.0),
                "Sum" => worth(&said.expr()) == Some(0.0),
                _ => true,
            };
            if !same {
                return Err(format!(
                    "{label}: {law} contradicts the law of a concatenation"
                ));
            }
        }
        let missing = |what: &str| format!("{label}: no law gives the image of {what}");
        let one = unit.ok_or(missing("one byte"))?;
        let both = both.ok_or(missing("a concatenation"))?;
        let none = match (none, stem(self.root(&op.output))) {
            (Some(none), _) => none,
            (None, "String") => text(""),
            (None, "List") => make("List", []),
            _ => return Err(missing("\"\"")),
        };
        let start = [make("From", [int(1)]), var(whole).to("Length").to("To")];
        let look = var(whole).with(at, [var("From")]);
        let entry = look.holding(entry, none.clone(), one);
        let more = var("From").with("Eq", [var("To")]).choosing(both, entry);
        Ok(vec![
            named(&span, op.output.clone()),
            op.body(var(whole).with(&span, start)),
            passage(
                vec![ty("From"), input.clone(), ty("To")],
                ty(&span),
                var("To").with("Lt", [var("From")]).choosing(more, none),
            ),
        ])
    }

    fn sorted(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Bodies, String> {
        let (mut ascending, mut ties) = (false, false);
        for (l, r) in laws {
            let subject = |t: &Term| matches!(t, Call(n, a) if *n == op.name && a.len() == 1);
            match (l, r) {
                (Call(asc, a), r) if asc == "Ascending" && is_true(r) && subject(&a[0]) => {
                    ascending = true;
                }
                (Call(x, a), Call(y, b))
                    if x == "Ties" && y == "Ties" && subject(&a[0]) && a[1] == b[1] =>
                {
                    ties = true;
                }
                _ => return Err(format!("{}: cannot use {}", op.label, self.law(l, r))),
            }
        }
        lists::derive(&op.head, ascending, ties).map_err(|e| format!("{}: {e}", op.label))
    }

    // The image of one entry and of a concatenation.
    fn folded(&self, op: &Operation, laws: &[&(Term, Term)]) -> Result<Bodies, String> {
        let (mut image, mut order) = (None, None);
        for (l, r) in laws {
            let Call(_, args) = l else { continue };
            let law = self.law(l, r);
            let wrong = || format!("{}: cannot use {law}", op.label);
            let again = match args.first() {
                Some(Call(n, all)) if n == "List" && all.is_empty() => {
                    // Follows from the image of a concatenation.
                    if *r != call("List", []) {
                        return Err(format!(
                            "{}: {law} contradicts the law of a concatenation, whose image of an empty list is empty",
                            op.label
                        ));
                    }
                    false
                }
                Some(Call(n, all)) if n == "List" => {
                    let said = one(r, &all[0]).ok_or_else(wrong)?;
                    let other = image.replace(said.clone());
                    other.is_some_and(|other| other != said)
                }
                Some(Call(n, all)) if n == "Joined" => {
                    let half = |t: &Term| match t {
                        Call(n, a) if *n == op.name && a[1..] == args[1..] => {
                            all.iter().position(|x| *x == a[0])
                        }
                        _ => None,
                    };
                    let parts = match r {
                        Call(j, parts) if j == "Joined" => parts.iter().map(half),
                        _ => return Err(wrong()),
                    };
                    let backwards = match parts.collect::<Option<Vec<_>>>().as_deref() {
                        Some([0, 1]) => false,
                        Some([1, 0]) => true,
                        _ => return Err(wrong()),
                    };
                    let other = order.replace(backwards);
                    other.is_some_and(|other| other != backwards)
                }
                _ => return Err(wrong()),
            };
            if again {
                return Err(format!("{}: {law} contradicts another law", op.label));
            }
        }
        let missing = |what: &str| format!("{}: no law gives the image of {what}", op.label);
        let image = image.ok_or(missing("one entry"))?;
        let order = order.ok_or(missing("a concatenation"))?;
        let body = words::derive(&op.inputs, &op.output, order, &image);
        body.map(|body| vec![op.body(body)])
            .map_err(|e| format!("{}: {e}", op.label))
    }
}

// What a text of `Int < Length(W(X))` gives, if the whole is read when
// it is as long.
fn beginning(value: &Expr, written: &Term, whole: &Term) -> Option<Expr> {
    let Expr::Match {
        scrutinee, arms, ..
    } = value
    else {
        return None;
    };
    let length = call("Length", [written.clone()]);
    let [no, yes] = &arms[..] else { return None };
    let ([no], [yes]) = (&no.body.exprs[..], &yes.body.exprs[..]) else {
        return None;
    };
    let (all, begun) = match Term::new(scrutinee).ok()? {
        Call(sign, args) if args[..] == [Name("Int".into()), length] => match &sign[..] {
            "Lt" => (no, yes),
            "Ge" => (yes, no),
            _ => return None,
        },
        _ => return None,
    };
    (Term::new(all).ok()? == *whole).then(|| begun.clone())
}

// A number as it is written, with a `-` or without.
fn decimal(signed: bool) -> Form {
    use grammar::Piece::{Maybe, Star};
    let digits = vec![any(b'1'..=b'9'), Star(vec![any(b'0'..=b'9')])];
    let minus = signed.then(|| Maybe(grammar::fixed(b"-")));
    let all = minus.into_iter().chain(digits).collect();
    either(vec![grammar::fixed(b"0"), all])
}

fn is_empty(t: &Term) -> bool {
    match t {
        Literal(Expr::StringLit { value, .. }) => value.is_empty(),
        t => *t == call("List", []),
    }
}

// The number that is written.
fn worth(e: &Expr) -> Option<f64> {
    match e {
        Expr::IntLit { value, .. } => Some(*value as f64),
        Expr::FloatLit { value, .. } => Some(*value),
        _ => None,
    }
}

// The value itself when it passes every test.
fn kept(op: &Operation, tests: Vec<Expr>, others: Option<Expr>) -> Result<Item, String> {
    let all = tests.into_iter().reduce(|a, b| a.with("And", [b]));
    let (label, input) = (&op.label, stem(&op.inputs[0]));
    let some = op.wrapped().unwrap_or("Some");
    let none = match (others, some) {
        (Some(others), _) => others,
        (None, "Ok") => return Err(format!("{label}: no law speaks of any other {input}")),
        (None, _) => make("None", []),
    };
    Ok(op.body(all.ok_or("no law")?.choosing(none, var(input).to(some))))
}

// What becomes of a list with one entry.
fn one(image: &Term, entry: &Term) -> Option<words::Image> {
    use words::Image::{Each, Itself, Kept};
    let one_of = |args: &[Term]| *args == [entry.clone()];
    match image {
        Call(n, all) if n == "List" && one_of(all) => Some(Itself),
        Call(n, all) if n == "List" => match &all[..] {
            [Call(f, args)] if one_of(args) => Some(Each(f.clone())),
            _ => None,
        },
        Case(test, arms) => {
            let Call(f, args) = &**test else { return None };
            let get = |tag: &str| arms.iter().find(|(t, _)| t == tag).map(|(_, a)| a);
            let empty = *get("False")? == call("List", []);
            let kept = one(get("True")?, entry)? == Itself;
            (empty && one_of(args) && kept).then(|| Kept(f.clone()))
        }
        _ => None,
    }
}

/// What each type of a file without parameters stands for.
pub fn types_of(module: Module) -> Vec<(String, Known)> {
    let items: Vec<_> = settled(module).items.iter().map(bare).collect();
    let sides = items.iter().filter_map(|item| match item {
        Item::Function(f) => f.sides(),
        _ => None,
    });
    let raw = sides.collect::<Vec<_>>();
    let laws = raw.iter();
    let laws = laws.filter_map(|(l, r)| Some((Term::new(l).ok()?, Term::new(r).ok()?)));
    let laws = laws.collect::<Vec<_>>();
    let known = |def: &TypeDef| {
        let name = &def.name.name;
        let shapes = raw.iter().filter_map(|(l, r)| shape_of(l, r, name));
        Known {
            def: def.clone(),
            bounds: laws.iter().filter_map(|(l, r)| bound(l, r, name)).collect(),
            shapes: shapes.collect(),
            holds: vec![],
        }
    };
    let types = items.iter().filter_map(|item| match item {
        Item::TypeDef(def) if def.generic_params.is_empty() => {
            Some((def.name.name.clone(), known(def)))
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

/// An input as a law names it, and its variants.
type Subject = (Expr, Vec<TypeExpr>);

/// For each input the variant a law speaks of, if one, and its value.
type Row = (Vec<Option<String>>, Expr);

/// A shape, what it gives, and the text as the law has it.
type Told = (Vec<Shape>, Expr, Expr);

// `inputs -> Op`, where an input is any value, a variant or a variant and
// what it holds.
fn row(l: &Expr, r: &Expr, op: &str, subjects: &[Subject]) -> Option<Row> {
    let inputs = given(l, op)?;
    if inputs.len() != subjects.len() {
        return None;
    }
    let mut row = vec![None; subjects.len()];
    let mut taken = vec![false; subjects.len()];
    let mut value = r.clone();
    // Those that say which input they are come first.
    let vague = |e: &&Expr| matches!(e, Expr::Ident(_)) && !subjects.iter().any(|s| s.0 == **e);
    let (last, first): (Vec<&Expr>, Vec<&Expr>) = inputs.into_iter().partition(vague);
    for input in first.into_iter().chain(last) {
        let mut take = |fits: &dyn Fn(&Subject) -> bool| {
            let at = (0..subjects.len()).find(|&i| !taken[i] && fits(&subjects[i]))?;
            taken[at] = true;
            Some(at)
        };
        let variant = |tag: &str| {
            let tag = tag.to_string();
            move |s: &Subject| s.1.iter().any(|t| stem(t) == tag)
        };
        match input {
            Expr::Ident(id) => {
                if take(&|s| s.0 == *input).is_some() {
                    continue;
                }
                // `Bool` is the one input of two that no variant names.
                let of = |s: &Expr| matches!(s, Expr::FieldAccess { receiver, .. } if **receiver == *input);
                if let Some(at) = take(&|s| of(&s.0)) {
                    put(&mut value, input, &subjects[at].0);
                    continue;
                }
                let at = take(&variant(&id.name))?;
                row[at] = Some(id.name.clone());
            }
            Expr::FieldAccess { .. } => {
                take(&|s| s.0 == *input)?;
            }
            // `None()`, and `Some(T)` which is written `T -> Some`.
            Expr::Constructor { name, args, .. } if args.is_empty() => {
                // `None => Decoded`, one variant by its name.
                let itself = var(&name.name);
                if name.name != "List" && take(&|s| s.0 == itself).is_some() {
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
                let arm = subjects[at].1.iter().find(|t| stem(t) == method.name)?;
                match (&**receiver, held(arm)) {
                    (Expr::Ident(id), [holds, ..]) if stem(holds) == id.name => {}
                    // `T 1` and `T 2`: each by a name of its own.
                    (Expr::FieldAccess { receiver: of, .. }, [holds, ..])
                        if **of == var(stem(holds)) =>
                    {
                        put(&mut value, receiver, &var(&aside(arm, at)));
                    }
                    _ => return None,
                }
                row[at] = Some(method.name.clone());
            }
            _ => return None,
        }
    }
    Some((row, value))
}

// The name of what the input at `at` holds in this `case`.
fn aside(case: &TypeExpr, at: usize) -> String {
    let case = crate::ast::type_expr_canonical(case);
    let letters = case.chars().filter(|c| c.is_ascii_alphanumeric());
    format!("Aside{}{at}", letters.collect::<String>())
}

// What a call to `op` is given.
fn given<'a>(e: &'a Expr, op: &str) -> Option<Vec<&'a Expr>> {
    let (first, args) = match e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == op => (Some(&**receiver), args),
        Expr::Constructor { name, args, .. } if name.name == op => (None, args),
        _ => return None,
    };
    Some(first.into_iter().chain(flat(args)).collect())
}

// The inputs of a call to a constructor.
fn called(e: &Expr, op: &Operation) -> Option<Vec<Expr>> {
    let inputs = given(e, &op.name)?;
    (inputs.len() == op.inputs.len()).then(|| inputs.into_iter().cloned().collect())
}

// `first -> Joined(rest -> Op)` as `Before -> Joined(first) -> After(rest)`,
// wherever the value ends. Whether there was one, or None if the rest is
// used in another way.
fn handed_on(e: &mut Expr, op: &Operation, repeats: &dyn Fn(&[Expr]) -> bool) -> Option<bool> {
    if let Expr::Match {
        scrutinee, arms, ..
    } = e
    {
        if says(scrutinee, &op.name) {
            return None;
        }
        let mut again = false;
        for arm in arms {
            let [value] = &mut arm.body.exprs[..] else {
                return None;
            };
            again |= handed_on(value, op, repeats)?;
            if let TypeExpr::Named { name, .. } = &mut arm.return_ty {
                *name = format!("{}After", op.name);
            }
        }
        return Some(again);
    }
    // The name of the list is only told.
    if let Some(list) = argument(e, &op.name) {
        *e = list.clone();
    }
    let (before, after) = (format!("{}Before", op.name), format!("{}After", op.name));
    let (first, rest) = match &*e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == "Joined" && args.len() == 1 => {
            match called(&args[0], op).filter(|given| repeats(given)) {
                Some(rest) => ((**receiver).clone(), Some(rest)),
                None => (e.clone(), None),
            }
        }
        _ => (e.clone(), None),
    };
    if says(&first, &op.name) || rest.iter().flatten().any(|r| says(r, &op.name)) {
        return None;
    }
    let again = rest.is_some();
    // One more entry needs no copy of the others.
    let joined = match first {
        Expr::Constructor { name, args, .. } if name.name == "List" && args.is_empty() => {
            var(&before)
        }
        Expr::Constructor { name, args, .. }
            if name.name == "List" && !matches!(args[..], [Expr::ProductValue { .. }]) =>
        {
            var(&before).with("Append", args)
        }
        first => var(&before).with("Joined", [first]),
    };
    *e = match rest {
        Some(fields) => joined.to(&before).with(&after, fields),
        None => joined.to(&after),
    };
    Some(again)
}

// `e` with the inputs that `said` names marked, but not another value of the
// same name that an arm or a lambda binds.
fn marked(e: &Expr, said: &Expr) -> Expr {
    let mut marks = HashMap::new();
    any_within(said, &mut |e| {
        if let Expr::Ident(id) = e {
            marks.insert(id.name.clone(), var(&format!("@{}", id.name)));
        }
        false
    });
    let mut e = e.clone();
    crate::ast::replace_in(&mut e, &marks, &Default::default());
    e
}

// `to` where `from` was written, either may be a field.
fn put(e: &mut Expr, from: &Expr, to: &Expr) {
    if e == from {
        *e = to.clone();
    } else if !matches!(e, Expr::FieldAccess { .. } | Expr::Lambda { .. }) {
        within(e).into_iter().for_each(|x| put(x, from, to));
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
fn elide(e: &mut Expr, ty: &TypeExpr) {
    let Expr::Match { arms, .. } = e else { return };
    for arm in arms {
        if arm.return_ty == *ty {
            arm.return_ty = crate::ast::elided_return_ty(NOWHERE);
        }
        if let Some(last) = arm.body.exprs.last_mut() {
            elide(last, ty);
        }
    }
}

// One dispatch after the other, on the inputs the laws tell apart.
fn dispatched(op: &Operation, subjects: &[Subject], rows: &[Row]) -> Result<Expr, String> {
    let Some(at) = (0..subjects.len()).find(|&i| rows.iter().any(|r| r.0[i].is_some())) else {
        let shown = |e: &Expr| Term::new(e).map_or("…".into(), |t| t.to_string());
        return match rows {
            [one] => Ok(one.1.clone()),
            [one, other, ..] => Err(format!(
                "two laws hold at once, they give {} and {}",
                shown(&one.1),
                shown(&other.1)
            )),
            [] => Err("no law says what it gives".into()),
        };
    };
    let mut arms = Vec::new();
    for variant in &subjects[at].1 {
        let tag = stem(variant);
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
        let aside = aside(variant, at);
        let mut body = dispatched(op, subjects, &left)?;
        if any_within(&body, &mut |e| *e == var(&aside)) {
            let holds = &held(variant)[0];
            let letters = op.letters(holds).into_iter().map(|p| ty(&p.name.name));
            let arms = vec![arm(of(&aside, letters.collect()), body)];
            body = var(stem(holds)).to(&aside).told(arms);
        }
        arms.push(arm(variant.clone(), body));
    }
    Ok(subjects[at].0.clone().told(arms))
}

// The base of a number, the values of its digits with how far the bytes are
// from them, and whether no digit at all is 0.
struct Digits {
    base: i64,
    runs: Vec<(i64, i64, i64)>,
    empty: bool,
}

// The inputs as a header has them, several of one type at once.
fn together(inputs: &[TypeExpr]) -> Vec<TypeExpr> {
    let same = inputs.chunk_by(|a, b| a == b);
    same.map(|all| crate::made::times(all[0].clone(), all.len()))
        .collect()
}

// `name` of `values`.
fn pipe(name: &str, mut values: Vec<Expr>) -> Expr {
    match values.is_empty() {
        true => make(name, []),
        false => values.remove(0).with(name, values),
    }
}

// A negative number has no literal.
fn moved(e: Expr, by: i64) -> Expr {
    match by {
        0.. => e.by("Sum", by),
        by => e.by("Difference", -by),
    }
}

// The byte of the run that `worth` is in. The last runs come first, each
// with where it ends.
fn by_run(mut runs: impl Iterator<Item = (i64, Expr)>, worth: impl Fn() -> Expr) -> Expr {
    let (_, last) = runs.next().expect("a run");
    runs.fold(last, |rest, (to, byte)| {
        worth().by("Le", to).choosing(rest, byte)
    })
}

// What a `held` that may be missing is under the name `to`, or `none`.
fn unless(to: &str, held: &str, none: Expr) -> Item {
    let body = var("Option").holding(ty(held), none, var(held));
    passage(vec![of("Option", vec![ty(held)])], ty(to), body)
}

// Whether the byte at a place may be there, and what may: a place of the
// end counts from 1, and the others are in a block.
fn placed(name: &str, right: &str, block: &[Vec<u8>], end: &[Vec<u8>]) -> (Expr, Expr) {
    let byte = || var(&format!("{name}Byte"));
    let same = block.iter().all(|set| *set == block[0]);
    let mut all = Vec::new();
    for (n, set) in end.iter().enumerate() {
        let place = var(&format!("{name}Place"));
        all.push((place.by("Eq", n as i64 + 1), set));
    }
    for (n, set) in block.iter().enumerate().skip(1).filter(|_| !same) {
        let at = var(&format!("{name}At")).by("Difference", 1);
        let at = at.by("Remainder", block.len() as i64);
        all.push((at.by("Eq", n as i64), set));
    }
    let is_right = |set: &[u8]| {
        let runs = synthesis::runs(set).into_iter();
        let runs = runs.map(|(from, to)| match from == to {
            true => byte().by("Eq", from.into()),
            false => {
                let below = byte().by("Le", to.into());
                byte().by("Ge", from.into()).with("And", [below])
            }
        });
        let test = runs.reduce(|a, b| a.with("Or", [b]));
        test.expect("a byte").to(right)
    };
    let wanted = |set: &[u8]| text(synthesis::wanted(set));
    let mut out = (is_right(&block[0]), wanted(&block[0]));
    for (test, set) in all.into_iter().rev() {
        out = (
            test.clone().choosing(out.0, is_right(set)),
            test.choosing(out.1, wanted(set)),
        );
    }
    out
}

// What `e` multiplies, each 1 or more where `name` is.
fn factors(e: &Expr, name: &Expr) -> Option<Vec<Expr>> {
    let one = || Some(vec![e.clone()]);
    match e {
        Expr::IntLit { value: 1.., .. } => one(),
        e if e == name => one(),
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => match (&method.name[..], &args[..]) {
            ("Product", [other]) => {
                Some([factors(receiver, name)?, factors(other, name)?].concat())
            }
            ("Sum", [Expr::IntLit { value: 0.., .. }]) if **receiver == *name => one(),
            _ => None,
        },
        _ => None,
    }
}

// The blocks of a text from one to another: both halves of them, down to
// one block.
fn halves(name: &str, length: i64, block: Expr) -> Bodies {
    let [at, from, span, step, to] =
        ["At", "From", "Span", "Step", "To"].map(|part| format!("{name}{part}"));
    let string = || var("String");
    let middle = || var(&from).with("Sum", [var(&to)]).by("Quotient", 2);
    let first = var(&from).with(&span, [string(), middle().to(&to)]);
    let last = middle().by("Sum", 1).to(&from);
    let last = last.with(&span, [string(), var(&to)]);
    let one = var(&from).by("Difference", 1).by("Product", length);
    let one = one.by("Sum", 1).to(&at).with(&step, [string()]);
    let same = var(&from).with("Eq", [var(&to)]);
    let more = same.choosing(first.with("Joined", [last]), one);
    let past = var(&to).with("Lt", [var(&from)]);
    vec![
        named(&at, ty("Int")),
        named(&from, ty("Int")),
        named(&span, ty("String")),
        named(&step, ty("String")),
        named(&to, ty("Int")),
        passage(vec![ty(&at), ty("String")], ty(&step), block),
        passage(
            vec![ty(&from), ty("String"), ty(&to)],
            ty(&span),
            past.choosing(more, text("")),
        ),
    ]
}

// All the blocks of a text, where its length gives the `count` of them.
fn spans(name: &str, count: impl Fn(Expr) -> Expr) -> Expr {
    let last = count(var("String").to("Length")).to(&format!("{name}To"));
    let first = int(1).to(&format!("{name}From"));
    first.with(&format!("{name}Span"), [var("String"), last])
}

// A text with its holes filled.
fn filled(shape: &[Shape], fill: impl Fn(&Expr) -> Option<Expr>) -> Option<Expr> {
    let mut bytes = Vec::new();
    let mut parts = Vec::new();
    for piece in shape {
        match (piece, piece.hole()) {
            (Shape::Byte(b), _) => bytes.push(*b),
            (_, of) => {
                parts.push(raw(&String::from_utf8(std::mem::take(&mut bytes)).ok()?));
                parts.push(hole(fill(&of?)?));
            }
        }
    }
    parts.push(raw(&String::from_utf8(bytes).ok()?));
    Some(phrase(parts))
}

// What a text gives block by block, and at its end.
struct Blocks<'a> {
    op: &'a Operation,
    block: (Vec<Shape>, Expr),
    ends: Vec<(Vec<Shape>, Expr)>,
}

/// The shapes of the texts of each type, the bytes of others, and what is
/// kept of a text to make a list.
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
    As(Form),
}

impl Shape {
    // What a hole says.
    fn hole(&self) -> Option<Expr> {
        match self {
            Shape::Hole(of, number) => Some(hole_of(of, number)),
            _ => None,
        }
    }
}

fn hole_of(of: &str, number: &Option<String>) -> Expr {
    match number {
        Some(n) => var(of).part(n),
        None => var(of),
    }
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
    (said == text).then(|| pieces(text, "").ok())?
}

fn pieces(text: &Expr, label: &str) -> Result<Vec<Shape>, String> {
    let bytes = |s: &str| s.bytes().map(Shape::Byte).collect::<Vec<_>>();
    let parts = match text {
        Expr::FormatLit { parts, .. } => parts,
        Expr::StringLit { value, .. } => return Ok(bytes(value)),
        _ => return Err(format!("{label}: a law is about no text")),
    };
    let mut out = Vec::new();
    let mut twice = false;
    for part in parts {
        match part {
            LitPart::Static(fixed) => out.extend(bytes(fixed)),
            LitPart::Interp(hole) => {
                let hole = match Term::new(hole)? {
                    Name(n) => Shape::Hole(n, None),
                    Field(of, i) if matches!(*of, Name(_)) => Shape::Hole(of.to_string(), Some(i)),
                    t => return Err(format!("{label}: {{{t}}} is not the text of a type")),
                };
                twice |= out.contains(&hole);
                out.push(hole);
            }
        }
    }
    match twice {
        true => Err(format!(
            "{label}: {} is the same text twice, number them to tell them apart",
            quoted(&out)
        )),
        false => Ok(out),
    }
}

/// `shape` as the source writes it.
fn quoted(shape: &[Shape]) -> String {
    let one = |s: &Shape| match s {
        Shape::Byte(b) => (*b as char).to_string(),
        Shape::Hole(n, None) => format!("{{{}}}", written(n)),
        Shape::Hole(n, Some(i)) => format!("{{{} {i}}}", written(n)),
        Shape::As(_) => "…".into(),
    };
    format!("`\"{}\"`", shape.iter().map(one).collect::<String>())
}

impl Shapes<'_> {
    // `{Blank}{String}` and `{String}{Blank}` give what `String` gives:
    // the bytes that may go from either end.
    fn peeled(&self, op: &Operation, rows: &[Told]) -> Option<Vec<u8>> {
        let [one, two] = rows else { return None };
        let rest = Shape::Hole("String".into(), None);
        let less = |r: &Expr| argument(r, &op.name) == Some(&var("String"));
        let blank = match (&one.0[..], &two.0[..]) {
            ([a, x], [y, b]) | ([y, b], [a, x]) if a == b && *x == rest && *y == rest => a,
            _ => return None,
        };
        let Shape::Hole(blank, None) = blank else {
            return None;
        };
        let byte = |shape: &Vec<Shape>| match &shape[..] {
            [Shape::Byte(b)] => Some(*b),
            _ => None,
        };
        let all = self.texts.get(blank)?.iter().map(byte);
        let all = all.collect::<Option<Vec<_>>>()?;
        (less(&one.1) && less(&two.1)).then_some(all)
    }

    fn text(&self, name: &str) -> Result<Form, String> {
        self.joined(name, self.texts[name].clone())
    }

    // The same without speaking of another type.
    fn inlined(&self, name: &str, within: &mut Vec<String>) -> Result<Form, String> {
        let mut all = self.texts[name].clone();
        within.push(name.to_string());
        for piece in all.iter_mut().flatten() {
            let Shape::Hole(n, _) = piece else { continue };
            if n != name && self.texts.contains_key(n) {
                if within.contains(n) {
                    return Err(format!("{name}: {n} is a part of itself"));
                }
                *piece = Shape::As(self.inlined(n, within)?);
            }
        }
        within.pop();
        let text = self.joined(name, all)?;
        let other = |piece: &grammar::Piece| matches!(piece, grammar::Piece::Call(_));
        match grammar::holds(&text, &other) {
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
    fn joined(&self, name: &str, all: Vec<Vec<Shape>>) -> Result<Form, String> {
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
            let round = grammar::Piece::Star(self.choice(again)?);
            return Ok([self.choice(ends)?, vec![round]].concat());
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
            return Ok([first, end].concat());
        }
        let again = again.into_iter().map(|a| a[..a.len() - 1].to_vec());
        let round = [self.choice(again.collect())?, first.clone()].concat();
        if round.is_empty() {
            return Err(format!("{name}: a law says that it is itself"));
        }
        Ok([first, vec![grammar::Piece::Star(round)], end].concat())
    }

    // Alternatives, read from their first difference on.
    fn choice(&self, all: Vec<Vec<Shape>>) -> Result<Form, String> {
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
            out.push([first, self.choice(rest)?].concat());
        }
        Ok(match (out.is_empty(), empty) {
            (true, _) => vec![],
            (_, false) => either(out),
            (_, true) => vec![grammar::Piece::Maybe(either(out))],
        })
    }

    fn alike(&self, a: Option<&Shape>, b: Option<&Shape>) -> bool {
        match (a, b) {
            (Some(Shape::Hole(a, _)), Some(Shape::Hole(b, _))) => a == b,
            (a, b) => a == b,
        }
    }

    fn sequence(&self, all: &[Shape]) -> Result<Form, String> {
        let read = |name: &str| vec![grammar::Piece::Call(format!("{name}Read"))];
        let one = |s: &Shape| match s {
            Shape::Byte(b) => Ok(grammar::fixed(&[*b])),
            Shape::As(text) => Ok(text.clone()),
            Shape::Hole(n, _) if self.texts.contains_key(n) => Ok(read(n)),
            Shape::Hole(n, _) if n == "Byte" => Ok(vec![any(0..=255)]),
            Shape::Hole(n, _) if n == "String" => Ok(read(n)),
            Shape::Hole(n, _) => {
                let set = self.bytes.get(n);
                let set = set.ok_or(format!("{n}: no law says which texts it has"))?;
                Ok(vec![any(set.iter().copied())])
            }
        };
        let all = all.iter().map(one).collect::<Result<Vec<_>, String>>();
        Ok(all?.concat())
    }

    // The text of a list, with what of it is kept.
    fn list(&self, name: &str) -> Result<Form, String> {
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
                    Some((_, Some(list))) => said.push(Shape::As(self.list(&list)?)),
                    Some((Shape::Hole(n, _), None)) if self.texts.contains_key(&n) => {
                        let read = grammar::Piece::Keep(format!("{n}Read"));
                        said.push(Shape::As(vec![read]))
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
                        Call(n, args) if self.laws.fields(n).is_some() => &args[..],
                        Call(n, _) if self.laws.body(n).is_none() => return None,
                        one => std::slice::from_ref(one),
                    };
                    for mut field in fields {
                        while let Call(to, of) = field {
                            let label = self.laws.kind(to) == "String" && of.len() == 1;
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
            Call(to, args) if args.len() == 1 && self.laws.kind(to) == "List" => {
                self.kept(&args[0], out)
            }
            _ => None,
        }
    }
}

/// How a variant is written: `before`, a part read by itself, `after`.
struct Written {
    before: Vec<u8>,
    held: Option<Form>,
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

/// What an expression is worth, in terms of the entries.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    List(Vec<Factor>),
    Flag(bool),
    // A field of an entry, if there is one.
    Maybe(Option<(String, String)>),
    Length(Vec<Factor>),
}

/// What one law says of an operation.
#[derive(PartialEq)]
enum Line {
    All(view::Law),
    Case(Vec<Factor>, Rhs),
    Size(String, Size),
}

/// The size of a variant from those of its children.
type Size = Vec<(Fold, Part)>;

impl Line {
    // Whether both speak of the same values.
    fn meets(&self, other: &Line) -> bool {
        match (self, other) {
            (Line::Case(a, _), Line::Case(b, _)) => a == b,
            (Line::Size(a, _), Line::Size(b, _)) => a == b,
            (Line::All(_), Line::All(_)) => true,
            _ => false,
        }
    }
}

impl View<'_> {
    fn solve(&mut self, used: &mut [bool], done: &mut [bool]) -> Result<Bodies, String> {
        let laws = &self.laws.laws;
        let carrier = self.carrier;
        let mut view = view::View {
            carrier: carrier.to_string(),
            words: vec![],
            ascending: None,
            gap: None,
        };
        let mut keys = (None, false);
        let mut gaps = BTreeMap::new();
        let mut blocks: BTreeMap<usize, Vec<Line>> = BTreeMap::new();
        for variant in self.laws.cases(carrier).unwrap_or_default() {
            let tag = stem(variant);
            let of = |t: Term| call(&self.view.name, [t]);
            let (plain, made) = (of(Name(tag.into())), of(call(tag, [])));
            let at = laws.iter().position(|(l, _)| *l == plain || *l == made);
            let at = at.ok_or(format!("no law gives the {} of {tag}", self.view.name))?;
            used[at] = true;
            let Value::List(word) = self.eval(&laws[at].1, None)? else {
                return Err(format!("`{}` is not a sequence", laws[at].1));
            };
            let mut entries = word.iter();
            if let Some(Factor::Entry(parts)) = entries.find(|p| matches!(p, Factor::Entry(_))) {
                self.entry = parts.clone();
            }
            view.words.push((tag.to_string(), word));
        }
        for (i, (l, r)) in laws.iter().enumerate() {
            if used[i] {
                continue;
            }
            let wrong = || format!("cannot use {}", self.laws.labels[i]);
            match l {
                Call(name, args) if is_true(r) && (name == "Ascending" || name == "Distinct") => {
                    let field = match self.eval(&args[0], None)? {
                        Value::List(all) => match &all[..] {
                            [Factor::Name(f)] if f != carrier => f.clone(),
                            _ => self.entry[0].clone(),
                        },
                        _ => return Err(wrong()),
                    };
                    if name == "Ascending" {
                        keys.0 = Some(field);
                    } else {
                        keys.1 = true;
                    }
                    used[i] = true;
                }
                // Sizes at most `n` apart, said once from each side.
                Call(le, args) if is_true(r) && le == "Le" => {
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
                view.ascending = Some(field);
            }
            (None, distinct) => self.distinct = distinct,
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
            view.gap = Some(*gap as i32);
        }
        for (i, (l, r)) in laws.iter().enumerate() {
            if used[i] {
                continue;
            }
            // What another constructor of the file says of other types.
            let others = self.laws.ops.iter().filter(|o| !self.serves(o));
            let (left, right) = &self.laws.raw[i];
            let mut others =
                others.filter(|o| row(left, right, &o.name, &self.laws.subjects(o)).is_some());
            if others.next().is_some() {
                continue;
            }
            let law = &self.laws.labels[i];
            let read = self.read(l, r, &view.words);
            let Some((at, lines)) = read.map_err(|e| format!("{law}: {e}"))? else {
                continue;
            };
            used[i] = true;
            let known = blocks.entry(at).or_default();
            for line in lines {
                match known.iter().find(|k| k.meets(&line)) {
                    Some(old) if *old != line => {
                        let op = &self.laws.ops[at].label;
                        return Err(format!("{op}: {law} contradicts another law"));
                    }
                    Some(_) => {}
                    None => known.push(line),
                }
            }
        }
        let mut specs = Vec::new();
        for (at, op) in self.laws.ops.iter().enumerate() {
            if !self.serves(op) {
                continue;
            }
            let law = match blocks.remove(&at) {
                // The entries themselves.
                _ if std::ptr::eq(op, self.view) => {
                    view::Law::List((self.entry.len() == 1).then_some(0))
                }
                Some(lines) => self
                    .law(op, lines, &view.words)
                    .map_err(|e| format!("{}: {e}", op.label))?,
                None => return Err(format!("{}: no law says what it gives", op.label)),
            };
            done[at] = true;
            specs.push(view::Spec {
                head: op.head.clone(),
                label: op.label.clone(),
                law,
            });
        }
        view::derive(&self.laws.types, &view, &specs)
    }

    // What the laws of one operation say together.
    fn law(&self, op: &Operation, lines: Vec<Line>, words: &[Word]) -> Result<view::Law, String> {
        let mut cases = Vec::new();
        let mut sizes = BTreeMap::new();
        let mut all = None;
        for line in lines {
            match line {
                Line::All(law) => all = Some(law),
                Line::Case(pattern, image) => cases.push((pattern, image)),
                Line::Size(tag, size) => {
                    sizes.insert(tag, size);
                }
            }
        }
        match (all, cases.is_empty(), sizes.is_empty()) {
            (Some(law), true, true) => return Ok(law),
            (None, false, true) => return Ok(view::Law::Cases(cases)),
            (None, true, false) => {}
            _ => return Err("its laws do not speak of the same values".into()),
        }
        let mut measure = Measure {
            name: stem(&op.output).into(),
            base: 0,
            steps: vec![],
        };
        for (tag, word) in words {
            let size = sizes.remove(tag);
            let size = size.ok_or(format!("no law gives the size of {tag}"))?;
            match (word.is_empty(), &size[..]) {
                (false, _) => measure.steps.push((tag.clone(), size)),
                (true, [(_, Part::Number(n))]) => measure.base = *n,
                _ => return Err("expected the size of an empty value".into()),
            }
        }
        Ok(view::Law::Measure(measure))
    }

    // Whether an operation takes or gives such a collection.
    fn serves(&self, op: &Operation) -> bool {
        let all = op.inputs.iter().chain([&op.output]);
        { all }.any(|ty| stem(ty) == self.carrier || self.same(stem(ty)))
    }

    // The operation a law defines, and what it says case by case.
    fn read(
        &self,
        l: &Term,
        r: &Term,
        words: &[Word],
    ) -> Result<Option<(usize, Vec<Line>)>, String> {
        let ops = &self.laws.ops;
        let inner = match l {
            Call(view, args) if *view == self.view.name && args.len() == 1 => &args[0],
            l => l,
        };
        let Call(name, args) = inner else {
            return Ok(None);
        };
        let carrier = self.carrier;
        let whole = |word| Line::All(view::Law::Whole(Rhs::Word(word)));
        if name == carrier && args.is_empty() {
            let makes = |o: &Operation| o.inputs.is_empty() && stem(&o.output) == carrier;
            let at = ops.iter().position(makes);
            let at = at.ok_or(format!("nothing builds {name}()"))?;
            let Value::List(word) = self.eval(r, None)? else {
                return Err("expected a sequence".into());
            };
            return Ok(Some((at, vec![whole(word)])));
        }
        let Some(at) = ops.iter().position(|o| o.name == *name) else {
            return Ok(None);
        };
        let op = &ops[at];
        let said = match args.first() {
            Some(Name(v)) => Some(v),
            Some(Call(v, a)) if a.is_empty() => Some(v),
            _ => None,
        };
        if let Some((tag, word)) = words.iter().find(|(tag, _)| Some(tag) == said) {
            return Ok(Some((
                at,
                vec![Line::Size(tag.clone(), size(r, op, word)?)],
            )));
        }
        let input = |a: &Term| op.inputs.iter().any(|i| *a == Name(stem(i).into()));
        if args.first() != Some(&Name(carrier.into())) && !args.iter().all(input) {
            return Err(format!("a law about {name} starts from {carrier}"));
        }
        if let [_, key] = &args[..] {
            if !input(key) {
                return Err(format!("{key} is not an input of {name}"));
            }
        }
        if !self.asks(r) {
            let line = match self.eval(r, None)? {
                Value::List(all) => match &all[..] {
                    [Factor::Name(f)] if f != carrier => {
                        let field = self.entry.iter().position(|e| e == f);
                        let field = field.ok_or("the image must match the element type")?;
                        Line::All(view::Law::List(Some(field)))
                    }
                    all if self.sorted && all.len() > 1 => {
                        return Err("the result may be out of order or hold a key twice".into());
                    }
                    _ => whole(all),
                },
                Value::Length(all) if all == [Factor::Name(carrier.into())] => {
                    Line::All(view::Law::Count)
                }
                _ => return Err("nothing here depends on the entries".into()),
            };
            return Ok(Some((at, vec![line])));
        }
        let ordered = !op.ordered.is_empty();
        let mut lines = Vec::new();
        for hit in [false, true] {
            let seen = Some(Seen { ordered, hit });
            let image = match self.eval(r, seen)? {
                Value::List(all) => Rhs::Word(all),
                Value::Flag(so) => Rhs::Flag(so),
                Value::Maybe(None) => Rhs::Nothing,
                Value::Maybe(Some((entry, field))) => Rhs::Just(entry, field),
                Value::Length(_) => return Err("a length is not expected here".into()),
            };
            lines.push(Line::Case(self.word(seen), image));
        }
        Ok(Some((at, lines)))
    }

    // Whether a result depends on where a key is found.
    fn asks(&self, t: &Term) -> bool {
        ["Contains", "Filter"].iter().any(|n| t.mentions(n))
    }

    fn word(&self, seen: Option<Seen>) -> Vec<Factor> {
        let many = |s: &str| Factor::Name(s.into());
        let equal = Factor::Entry(vec!["Equal".into()]);
        match seen {
            None => vec![many(self.carrier)],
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
            _ => return Err(format!("`{t}` is not an entry")),
        })
    }

    // The value whose parts these are, all of them and in order.
    fn whole(&self, parts: &[Term]) -> Option<String> {
        let Field(of, _) = parts.first()? else {
            return None;
        };
        let Name(whole) = &**of else { return None };
        // A variant is taken apart by its own law.
        let mut variants = self.laws.cases(self.carrier)?.iter();
        if variants.any(|t| stem(t) == whole) {
            return None;
        }
        let body = std::slice::from_ref(self.laws.body(whole)?);
        let fields = self.laws.fields(whole).unwrap_or(body).iter();
        let named = |f| Field(Box::new(Name(whole.clone())), stem(f).to_string());
        (fields.map(named).collect::<Vec<_>>() == parts).then(|| whole.clone())
    }

    fn same(&self, name: &str) -> bool {
        let next = |name: &&str| self.laws.body(name).map(stem);
        std::iter::successors(next(&name), next).any(|of| of == self.carrier)
    }

    // The value of an expression on the sequence of entries.
    fn eval(&self, t: &Term, seen: Option<Seen>) -> Result<Value, String> {
        let list = |t: &Term| match self.eval(t, seen)? {
            Value::List(all) => Ok(all),
            _ => Err(format!("`{t}` is not a sequence")),
        };
        let equal = Factor::Entry(vec!["Equal".into()]);
        let unknown = || format!("nothing says what `{t}` is in terms of the entries");
        Ok(match t {
            Call(n, a) if *n == self.view.name && a.len() == 1 => match &a[0] {
                Name(c) if c == self.carrier => Value::List(self.word(seen)),
                // Another name of the same type.
                Name(c) if self.same(c) => Value::List(vec![Factor::Name(c.clone())]),
                Field(_, child) => Value::List(vec![Factor::Name(child.clone())]),
                _ => return Err(unknown()),
            },
            Call(n, a) if n == "Joined" && a.len() == 2 => {
                Value::List([list(&a[0])?, list(&a[1])?].concat())
            }
            Call(n, a) if n == "Append" && a.len() == 2 => {
                let entry = Factor::Entry(self.entry(&a[1])?);
                Value::List([list(&a[0])?, vec![entry]].concat())
            }
            Call(n, a) if n == "List" && a.is_empty() => Value::List(vec![]),
            Call(n, a) if n == "List" && a.len() == 1 => {
                Value::List(vec![Factor::Entry(self.entry(&a[0])?)])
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
                let image = |p: &Factor| match p {
                    Factor::Name(c) if c == self.carrier => Factor::Name(field.clone()),
                    Factor::Name(c) => Factor::Name(c.clone()),
                    Factor::Entry(e) => Factor::Entry(vec![e[0].clone(), field.clone()]),
                };
                Value::List(all.iter().map(image).collect())
            }
            Call(n, a) if n == "Contains" && a.len() == 2 => match self.eval(&a[0], seen) {
                Ok(Value::List(all)) => {
                    let found = |p: &Factor| matches!(p, Factor::Entry(e) if e[0] == "Equal");
                    Value::Flag(seen.is_some() && all.iter().any(found))
                }
                _ if a[0] == Name(self.carrier.into()) => Value::Flag(seen.is_some_and(|s| s.hit)),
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
                        self.carrier
                    ));
                }
                if matches!(&test[..], "Gt" | "Lt") && !seen.is_some_and(|s| s.ordered) {
                    return Err("nothing orders the keys, ask for Ord".into());
                }
                let side = |name: &str| Factor::Name(name.into());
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
                [Factor::Entry(e), ..] => match &e[..] {
                    [entry, field] => Value::Maybe(Some((entry.clone(), field.clone()))),
                    _ => return Err(unknown()),
                },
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

/// A variant and its entries.
type Word = (String, Vec<Factor>);

// A size from those of the children.
fn size(t: &Term, op: &Operation, word: &[Factor]) -> Result<Size, String> {
    let wrong = || format!("`{t}` is not a size");
    Ok(match t {
        Number(n) => {
            let n = u16::try_from(*n).map_err(|_| wrong())?;
            vec![(Fold::Sum, Part::Number(n.into()))]
        }
        Call(n, a) if *n == op.name => {
            let mut children = word.iter().filter(|f| matches!(f, Factor::Name(_)));
            let child = match &a[0] {
                Field(_, child) => children.position(|c| *c == Factor::Name(child.clone())),
                _ => None,
            };
            let child = child.ok_or(format!("`{t}` is not the size of a child"))?;
            vec![(Fold::Sum, Part::Child(child))]
        }
        Call(n, a) if (n == "Maximum" || n == "Sum") && a.len() == 2 => {
            let fold = match n == "Sum" {
                true => Fold::Sum,
                false => Fold::Maximum,
            };
            let mut all = size(&a[0], op, word)?;
            match &size(&a[1], op, word)?[..] {
                [(_, part)] => all.push((fold, part.clone())),
                _ => return Err(wrong()),
            }
            all
        }
        _ => return Err(wrong()),
    })
}
