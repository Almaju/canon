//! The copies a program needs of what is written with letters, asked of
//! `canonc` (`canonc/src/stamped/`): it reads the program packed and gives it
//! back with a type under each letter, the copies apart, and what was wrong.

use crate::ast::*;
use crate::checker::ruled::{unified, written, Places};
use crate::error::{CanonError, Span};
use crate::loader::carried_from;
use crate::packed::{packed, unpacked};

/// Spelled in every message on a condition that a type does not meet: what
/// the checker says of the copy is a consequence.
pub const UNSATISFIED: &str = "satisfy";

/// Puts in `module` a copy of each passage and type written with letters for
/// each use of it, ahead of its items. Gives what is wrong, and how many
/// copies there are.
pub fn expand(module: &mut Module) -> (Vec<CanonError>, usize) {
    let mut items = module.items.clone();
    let mut marks = String::new();
    for item in &mut items {
        marks.push(mark(item));
        if let Item::Function(f) = item {
            unified(f);
            f.body.exprs.iter_mut().for_each(ordered);
        }
    }
    let program = |items: Vec<Item>| Module {
        imports: Vec::new(),
        items,
        span: module.span,
        wit: None,
    };
    let asked = items.iter().map(|item| match item {
        Item::Function(f) => Item::Function(written(f.clone())),
        item => item.clone(),
    });
    let brief = packed(&program(asked.collect()))
        .map(|items| format!("{}:{marks}{}:{items}", marks.len(), items.len()));
    let error = |message: String, span| CanonError::CheckError { message, span };
    let Some(answer) = brief.and_then(|brief| crate::codegen::canonc::said("stamped", brief))
    else {
        let message = "the compiler stopped on what this program writes with letters";
        return (vec![error(message.to_string(), module.span)], 0);
    };
    let mut places = Places::default();
    for (n, item) in items.iter().enumerate() {
        places.item(item, &(n + 1).to_string());
    }
    let mut answer = &answer[..];
    let mut sheet = || {
        let (len, rest) = answer.split_once(':')?;
        let (sheet, rest) = rest.split_at(len.parse().ok()?);
        answer = rest;
        Some(sheet)
    };
    let faults = sheet().unwrap_or_default().lines();
    let mut errors: Vec<CanonError> = Vec::new();
    for (place, message) in faults.filter_map(|line| line.split_once(' ')) {
        let span = places.0.get(place).copied().unwrap_or(module.span);
        if !errors
            .iter()
            .any(|e| e.message() == message && *e.span() == span)
        {
            errors.push(error(message.to_string(), span));
        }
    }
    let (Some(origins), Some(copies), Some(own)) = (sheet(), sheet(), sheet()) else {
        return (errors, 0);
    };
    let mut copies: Vec<Item> = std::iter::zip(origins.lines(), unpacked(copies).items)
        .map(|(origin, by)| {
            let rank = origin
                .split('.')
                .next()
                .and_then(|n| n.parse::<usize>().ok());
            let item = &module.items[rank.expect("a copy is of an item") - 1];
            let span = places.0.get(origin).copied();
            copy(item, by, span.unwrap_or(module.span))
        })
        .collect();
    let minted = copies.len();
    let mut own = unpacked(own).items.into_iter();
    for item in &mut module.items {
        if !is_schema(item) {
            follow(item, own.next().expect("each item is given back"));
        }
    }
    copies.append(&mut module.items);
    module.items = copies;
    (errors, minted)
}

/// How `canonc` tells an item from another: a binding, an entry, an example, a
/// law, or none of them.
fn mark(item: &Item) -> char {
    match item {
        Item::Function(f) if f.is_law() => 'l',
        Item::Function(f) if f.sides().is_some() => 'x',
        Item::Function(f) if f.extern_wasm.is_some() => 'b',
        Item::Function(f) => match entry_world_of(&f.return_ty) {
            Some(EntryWorld::Cli) => 'e',
            // Of the passages giving a `Response`, the one a request comes to.
            Some(EntryWorld::Http) if carried_from(f).contains("Request") => 'e',
            _ => 'o',
        },
        Item::TypeDef(_) => 'o',
    }
}

/// Whether `item` is written with letters: its copies stand for it.
pub(crate) fn is_schema(item: &Item) -> bool {
    match item {
        Item::TypeDef(t) => !t.generic_params.is_empty(),
        Item::Function(f) => !f.generic_params.is_empty() && !f.is_law(),
    }
}

/// Puts the arms of each dispatch in the order they are packed in.
fn ordered(e: &mut Expr) {
    if let Expr::Match { arms, .. } = e {
        arms.sort_by_key(|arm| arm.rank());
    }
    within(e).into_iter().for_each(ordered);
}

/// The copy `by` of `item`, written where it is; a type that a copy needs is
/// at `span`.
fn copy(item: &Item, by: Item, span: Span) -> Item {
    match (item, by) {
        (Item::TypeDef(t), Item::TypeDef(by)) if t.name.name == head(&by.name.name) => {
            let mut copy = item.clone();
            let name = by.name.name.clone();
            follow(&mut copy, Item::TypeDef(by));
            if let Item::TypeDef(t) = &mut copy {
                t.name.name = name;
            }
            copy
        }
        (_, Item::TypeDef(mut by)) => {
            let at = match item {
                Item::Function(f) if span == f.span => f.name.span,
                _ => span,
            };
            (by.name.span, by.span) = (at, span);
            Item::TypeDef(by)
        }
        (_, by) => {
            let mut copy = item.clone();
            follow(&mut copy, by);
            copy
        }
    }
}

fn head(name: &str) -> &str {
    name.split('<').next().unwrap_or(name)
}

/// Gives `item` the types and the names of `by`, the same one with a type
/// under each letter.
fn follow(item: &mut Item, by: Item) {
    match (item, by) {
        (Item::TypeDef(t), Item::TypeDef(by)) => {
            t.generic_params.clear();
            retype(&mut t.body, by.body);
        }
        (Item::Function(f), Item::Function(by)) => header(f, by),
        _ => unreachable!("an item is of one kind"),
    }
}

fn header(f: &mut FunctionDef, by: FunctionDef) {
    f.generic_params.clear();
    f.body.exprs.iter_mut().for_each(ordered);
    let own = f.body.exprs.iter_mut();
    own.zip(by.body.exprs).for_each(|(e, by)| retell(e, by));
    let mut inputs: Vec<TypeExpr> = by.params.into_iter().flat_map(|p| factors(p.ty)).collect();
    if f.extern_wasm.as_ref().is_some_and(|e| e.is_async) {
        return;
    }
    let is_built = constructed_type_name(&f.return_ty).as_ref() == Some(&f.name.name);
    retype(&mut f.return_ty, by.return_ty);
    let built = constructed_type_name(&f.return_ty);
    match &mut f.receiver {
        Some(r) if f.name.name == "Self" => r.name = built.unwrap_or_default(),
        Some(r) => {
            if let TypeExpr::Named { name, .. } = inputs.remove(0) {
                r.name = name;
            }
            if is_built {
                f.name.name = built.unwrap_or_default();
            }
        }
        None => {}
    }
    let mut inputs = inputs.into_iter();
    for param in &mut f.params {
        let own: Vec<&mut TypeExpr> = match &mut param.ty {
            TypeExpr::Product { fields, .. } => fields.iter_mut().collect(),
            ty => vec![ty],
        };
        own.into_iter()
            .zip(&mut inputs)
            .for_each(|(ty, by)| retype(ty, by));
    }
}

fn factors(ty: TypeExpr) -> Vec<TypeExpr> {
    match ty {
        TypeExpr::Product { fields, .. } => fields,
        ty => vec![ty],
    }
}

/// Makes `ty` the type `by`, written where it was.
fn retype(ty: &mut TypeExpr, by: TypeExpr) {
    match (ty, by) {
        (
            TypeExpr::Named { name, generics, .. },
            TypeExpr::Named {
                name: to,
                generics: of,
                ..
            },
        ) => {
            *name = to;
            match generics.len() == of.len() {
                true => retypes(generics, of),
                false => *generics = of,
            }
        }
        (TypeExpr::Repeat { ty, .. }, TypeExpr::Repeat { ty: by, .. }) => retype(ty, *by),
        (
            TypeExpr::Product { fields, .. }
            | TypeExpr::Union {
                variants: fields, ..
            },
            TypeExpr::Product { fields: by, .. } | TypeExpr::Union { variants: by, .. },
        ) => retypes(fields, by),
        (
            TypeExpr::Function {
                params, return_ty, ..
            },
            TypeExpr::Function {
                params: by,
                return_ty: gives,
                ..
            },
        ) => {
            let by: Vec<TypeExpr> = by.into_iter().flat_map(factors).collect();
            let own = params.iter_mut().flat_map(|ty| match ty {
                TypeExpr::Product { fields, .. } => fields.iter_mut().collect(),
                ty => vec![ty],
            });
            own.zip(by).for_each(|(ty, by)| retype(ty, by));
            retype(return_ty, *gives);
        }
        (ty, by) => *ty = by,
    }
}

fn retypes(types: &mut [TypeExpr], by: Vec<TypeExpr>) {
    types.iter_mut().zip(by).for_each(|(ty, by)| retype(ty, by));
}

/// Each value handed to a call, one by one.
fn handed(args: &mut [Expr]) -> Vec<&mut Expr> {
    let each = args.iter_mut().flat_map(|arg| match arg {
        Expr::ProductValue { fields, .. } => fields.iter_mut().collect(),
        arg => vec![arg],
    });
    each.collect()
}

fn hand(args: &mut [Expr], by: Vec<Expr>) {
    let by = by.into_iter().flat_map(|arg| match arg {
        Expr::ProductValue { fields, .. } => fields,
        arg => vec![arg],
    });
    let own = handed(args).into_iter();
    own.zip(by).for_each(|(e, by)| retell(e, by));
}

fn steps(e: &Expr) -> usize {
    match e {
        Expr::MethodCall { receiver: e, .. }
        | Expr::Match { scrutinee: e, .. }
        | Expr::Try { inner: e, .. }
        | Expr::FieldAccess { receiver: e, .. } => steps(e) + 1,
        _ => 0,
    }
}

/// Gives `e` the types and the names of `by`, the same one with a type under
/// each letter. What a hole of JSON holds may be written by one more step.
fn retell(e: &mut Expr, by: Expr) {
    match (e, by) {
        (Expr::Ident(id), Expr::Ident(by)) => id.name = by.name,
        (
            Expr::Constructor {
                name,
                type_args,
                args,
                ..
            },
            Expr::Constructor {
                name: to,
                type_args: of,
                args: by,
                ..
            },
        ) => {
            name.name = to.name;
            regive(type_args, of);
            hand(args, by);
        }
        (
            Expr::MethodCall {
                receiver,
                method,
                type_args,
                args,
                ..
            },
            Expr::MethodCall {
                receiver: from,
                method: to,
                type_args: of,
                args: by,
                ..
            },
        ) => {
            retell(receiver, *from);
            method.name = to.name;
            regive(type_args, of);
            hand(args, by);
        }
        (
            Expr::Match {
                scrutinee, arms, ..
            },
            Expr::Match {
                scrutinee: from,
                arms: by,
                ..
            },
        ) => {
            retell(scrutinee, *from);
            for (arm, by) in arms.iter_mut().zip(by) {
                if arm.literals.is_empty() {
                    retype(&mut arm.param_ty, by.param_ty);
                }
                if !is_elided_return_ty(&arm.return_ty) {
                    retype(&mut arm.return_ty, by.return_ty);
                }
                let own = arm.body.exprs.iter_mut();
                own.zip(by.body.exprs).for_each(|(e, by)| retell(e, by));
            }
        }
        (Expr::Try { inner, .. }, Expr::Try { inner: by, .. }) => retell(inner, *by),
        (
            Expr::FieldAccess {
                receiver, field, ..
            },
            Expr::FieldAccess {
                receiver: from,
                field: to,
                ..
            },
        ) => {
            retell(receiver, *from);
            field.name = to.name;
        }
        (
            Expr::Lambda {
                params,
                return_ty,
                body,
                ..
            },
            Expr::Lambda {
                params: by,
                return_ty: gives,
                body: told,
                ..
            },
        ) => {
            let by = by.into_iter().flat_map(|p| factors(p.ty));
            let own = params.iter_mut().flat_map(|p| match &mut p.ty {
                TypeExpr::Product { fields, .. } => fields.iter_mut().collect(),
                ty => vec![ty],
            });
            own.zip(by).for_each(|(ty, by)| retype(ty, by));
            retype(return_ty, gives);
            let own = body.exprs.iter_mut();
            own.zip(told.exprs).for_each(|(e, by)| retell(e, by));
        }
        (
            Expr::JsonLit { parts, .. }
            | Expr::HtmlLit { parts, .. }
            | Expr::FormatLit { parts, .. },
            Expr::JsonLit { parts: by, .. }
            | Expr::HtmlLit { parts: by, .. }
            | Expr::FormatLit { parts: by, .. },
        ) => {
            for part in parts.iter_mut().zip(by) {
                let (LitPart::Interp(e), LitPart::Interp(by)) = part else {
                    continue;
                };
                match *by {
                    Expr::MethodCall {
                        receiver, method, ..
                    } if steps(&receiver) == steps(e) => {
                        retell(e, *receiver);
                        **e = (**e).clone().to(&method.name);
                    }
                    by => retell(e, by),
                }
            }
        }
        _ => {}
    }
}

/// Makes `types`, written between parentheses, those of `by`.
fn regive(types: &mut Vec<TypeExpr>, by: Vec<TypeExpr>) {
    match types.len() == by.len() {
        true => retypes(types, by),
        false => *types = by,
    }
}
