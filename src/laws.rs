//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::ast::{
    any_within, inputs, within, Block, Expr, FunctionDef, Item, Module, Param, TypeExpr,
};
use crate::error::{CanonError, Result};
use crate::made::{ty, var};
use crate::packed::{packed, unpacked};
use crate::settled::settled;
use crate::syntax::spans::{bare, placed};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// The name of a type, without what it holds.
fn stem(ty: &TypeExpr) -> &str {
    match ty {
        TypeExpr::Named { name, .. } => name,
        _ => "",
    }
}

/// What a type holds.
fn held(ty: &TypeExpr) -> &[TypeExpr] {
    match ty {
        TypeExpr::Named { generics, .. } => generics,
        _ => &[],
    }
}

fn names_of(item: &Item) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    crate::ast::each_name(&mut item.clone(), &mut |name, _| {
        out.insert(name.clone());
    });
    out
}

/// The file `module` when some of its passages wait for a body, then each
/// file that says what a type it leads to is, behind the names of those
/// types: `near` is the file that declares a type.
pub fn question(module: &Module, near: &dyn Fn(&str) -> Option<Rc<Module>>) -> Option<String> {
    let waits = |item: &Item| matches!(item, Item::Function(f) if f.body.exprs.is_empty() && f.extern_wasm.is_none());
    let module = settled(module.clone());
    if !module.items.iter().any(waits) {
        return None;
    }
    let mut asked: Vec<String> = module.items.iter().flat_map(names_of).collect();
    let mut seen: BTreeSet<String> = declared(&module);
    let mut files: Vec<(Vec<String>, Rc<Module>)> = Vec::new();
    while let Some(name) = asked.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(file) = near(&name) else { continue };
        asked.extend(told(&file, &name));
        match files.iter_mut().find(|(_, other)| Rc::ptr_eq(other, &file)) {
            Some((names, _)) => names.push(name),
            None => files.push((vec![name], file)),
        }
    }
    let sheet = |module: &Module| {
        packed(&Module {
            imports: Vec::new(),
            ..module.clone()
        })
    };
    let mut sheets = vec![sheet(&module)?];
    for (names, file) in files {
        sheets.extend([names.join(" "), sheet(&file)?]);
    }
    let sheets = sheets.iter().map(|s| format!("{}:{s}", s.len()));
    Some(sheets.collect())
}

/// Each file of `files` by the types without parameters that it declares.
pub fn by_type(files: impl IntoIterator<Item = Rc<Module>>) -> HashMap<String, Rc<Module>> {
    let mut out = HashMap::new();
    for file in files {
        for item in &file.items {
            if let Item::TypeDef(def) = item {
                if def.generic_params.is_empty() {
                    out.insert(def.name.name.clone(), file.clone());
                }
            }
        }
    }
    out
}

/// The names that what `file` says of its type `name` leads to: those of its
/// definition, and of the texts it is read from.
fn told(file: &Module, name: &str) -> BTreeSet<String> {
    let own = declared(file);
    let mut out = BTreeSet::new();
    let mut asked = vec![name.to_string()];
    while let Some(name) = asked.pop() {
        let of_it = file.items.iter().filter(|item| match item {
            Item::TypeDef(def) => def.name.name == name,
            Item::Function(f) => f.sides().is_some_and(|(l, _)| shape(l, &name).is_some()),
        });
        for found in of_it.flat_map(names_of) {
            if out.insert(found.clone()) && own.contains(&found) {
                asked.push(found);
            }
        }
    }
    out
}

/// What the answer to `question` is kept under.
pub fn key(question: &str) -> String {
    let mut hasher = DefaultHasher::new();
    question.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// The answers of `src/prelude_laws.txt`, each behind its key and its length.
pub fn kept(mut text: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (key, rest) = text.split_once(' ')?;
        let (length, rest) = rest.split_once(':')?;
        let (answer, rest) = rest.split_at(length.parse().ok()?);
        text = rest.trim_start();
        Some((key, answer))
    })
}

/// `module` as `answer` makes it: a program, or the place of a declaration
/// and why no body follows from it.
pub fn answered(module: &Module, answer: &str) -> Result<Module> {
    let module = settled(module.clone());
    let refusal = answer.strip_prefix('!').and_then(|a| a.split_once(':'));
    if let Some((rank, message)) = refusal {
        let at = rank.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        let item = at.and_then(|n| module.items.get(n));
        return Err(CanonError::CheckError {
            message: message.to_string(),
            span: item.map_or(module.span, Item::span),
        });
    }
    let mut items = unpacked(answer).items;
    placed(&mut items, &module.items);
    Ok(settled(Module { items, ..module }))
}

fn declared(module: &Module) -> BTreeSet<String> {
    let names = module.items.iter().filter_map(|item| match item {
        Item::TypeDef(def) => Some(def.name.name.clone()),
        Item::Function(_) => None,
    });
    names.collect()
}

/// The types of a file that were found from its laws.
pub fn names_found(given: &Module, found: &Module) -> Vec<String> {
    let given = declared(given);
    declared(found).difference(&given).cloned().collect()
}

/// A passage as its laws ask for it: by what name, from what, to what.
struct Operation {
    inputs: Vec<TypeExpr>,
    name: String,
    output: TypeExpr,
}

impl Operation {
    fn new(f: &FunctionDef) -> Self {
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
        Operation {
            name: stem(message.unwrap_or(peeled)).to_string(),
            inputs,
            output,
        }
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
        Item::Function(f) if f.sides().is_none() => Some(Operation::new(f)),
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

// `to` where `from` was written, either may be a field.
fn put(e: &mut Expr, from: &Expr, to: &Expr) {
    if e == from {
        *e = to.clone();
    } else if !matches!(e, Expr::FieldAccess { .. } | Expr::Lambda { .. }) {
        within(e).into_iter().for_each(|x| put(x, from, to));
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
