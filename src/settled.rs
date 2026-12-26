//! The program the passes read, from its declarations as a source writes
//! them: a function is the type it gives and the constructor of that type,
//! what a literal is filled with at compile time is part of its text, and
//! the arms of a dispatch are in order.

use crate::ast::*;
use crate::error::Result;
use crate::syntax::spans::numbered;
use std::collections::{HashMap, HashSet};

/// The program that `text`, a file of the core, declares.
pub fn read(text: &str, file: u32) -> Result<Module> {
    let written = crate::parser::Parser::read(text, file)?;
    Ok(settled(numbered(written, file)))
}

pub fn settled(mut module: Module) -> Module {
    let mut declared = HashSet::new();
    for item in &mut module.items {
        match item {
            Item::TypeDef(t) => {
                letters(&mut t.generic_params);
                flatten(&mut t.body);
            }
            Item::Function(f) => {
                if is_function(f) {
                    f.name.name = capitalised(&f.name.name);
                    declared.insert(f.name.name.clone());
                }
                letters(&mut f.generic_params);
                f.params.iter_mut().for_each(|p| flatten(&mut p.ty));
                flatten(&mut f.return_ty);
                f.body.exprs.iter_mut().for_each(settle);
            }
        }
    }
    module.items = split_functions(module.items, &declared);
    module
}

/// Whether `func` is declared as a function, `take<T> = Int * List<T> =>
/// List<T>`: named after another type than the one it gives.
pub fn is_function(func: &FunctionDef) -> bool {
    !func.anonymous
        && func.receiver.is_none()
        && func.params.len() == 1
        && is_function_name(&func.name.name)
}

fn is_function_name(name: &str) -> bool {
    name.starts_with(char::is_lowercase) && name != "main"
}

/// A function is written in lowercase and builds a type of its own that no
/// source can write, so every pass sees a constructor.
fn call(name: &mut Ident) {
    if is_function_name(&name.name) {
        name.name = capitalised(&name.name);
    }
}

fn letters(letters: &mut [GenericParam]) {
    for letter in letters {
        if let Some(TypeExpr::Named { name, .. }) = &mut letter.bound {
            *name = capitalised(name);
        }
    }
}

/// A product of one type is that type, and one inside another is part of it.
fn flatten(ty: &mut TypeExpr) {
    match ty {
        TypeExpr::Named { generics: of, .. } | TypeExpr::Union { variants: of, .. } => {
            of.iter_mut().for_each(flatten)
        }
        TypeExpr::Repeat { ty, .. } => flatten(ty),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            params.iter_mut().for_each(flatten);
            flatten(return_ty);
        }
        TypeExpr::Product { fields, .. } => {
            fields.iter_mut().for_each(flatten);
            let inner = std::mem::take(fields)
                .into_iter()
                .flat_map(|field| match field {
                    TypeExpr::Product { fields, .. } => fields,
                    field => vec![field],
                });
            *fields = inner.collect();
            if let [one] = &mut fields[..] {
                *ty = one.clone();
            }
        }
    }
}

fn settle(expr: &mut Expr) {
    match expr {
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
        Expr::Constructor {
            name,
            type_args,
            args,
            ..
        } => {
            call(name);
            type_args.iter_mut().for_each(flatten);
            args.iter_mut().for_each(settle);
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            piped,
            ..
        } => {
            *piped |= is_type_name(&method.name);
            if *piped {
                call(method);
            }
            settle(receiver);
            type_args.iter_mut().for_each(flatten);
            args.iter_mut().for_each(settle);
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            settle(scrutinee);
            arms.sort_by_key(crate::emit::arm_sort_key);
            for arm in arms {
                flatten(&mut arm.param_ty);
                flatten(&mut arm.return_ty);
                arm.body.exprs.iter_mut().for_each(settle);
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => settle(inner),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            params.iter_mut().for_each(|p| flatten(&mut p.ty));
            flatten(return_ty);
            body.exprs.iter_mut().for_each(settle);
        }
        Expr::ProductValue { fields, .. } => fields.iter_mut().for_each(settle),
        Expr::FieldAccess { receiver, .. } => settle(receiver),
        Expr::JsonLit { parts, .. }
        | Expr::HtmlLit { parts, .. }
        | Expr::FormatLit { parts, .. } => {
            for part in parts {
                if let LitPart::Interp(e) = part {
                    settle(e);
                }
            }
            fill(expr);
        }
    }
}

/// Puts in the text of the literal `expr` what its holes hold already: a
/// text, a number or a literal of the same kind. A format string with no
/// hole left is a text.
pub fn filled(mut expr: Expr) -> Expr {
    fill(&mut expr);
    expr
}

fn fill(expr: &mut Expr) {
    let (Expr::JsonLit { parts, .. } | Expr::HtmlLit { parts, .. } | Expr::FormatLit { parts, .. }) =
        expr
    else {
        return;
    };
    let given = std::mem::take(parts);
    let mut out: Vec<LitPart> = Vec::new();
    let push = |out: &mut Vec<LitPart>, text: &str| match out.last_mut() {
        Some(LitPart::Static(last)) => last.push_str(text),
        _ if text.is_empty() => {}
        _ => out.push(LitPart::Static(text.to_string())),
    };
    for part in given {
        let hole = match part {
            LitPart::Static(text) => {
                push(&mut out, &text);
                continue;
            }
            LitPart::Interp(hole) => hole,
        };
        match (&*expr, *hole) {
            (Expr::JsonLit { .. }, Expr::StringLit { value, .. }) => {
                push(&mut out, &json_encode_string(&value))
            }
            (Expr::HtmlLit { .. }, Expr::StringLit { value, .. }) => {
                push(&mut out, &html_encode_text(&value))
            }
            (_, Expr::StringLit { value, .. }) => push(&mut out, &value),
            (_, Expr::IntLit { value, .. }) => push(&mut out, &value.to_string()),
            (_, Expr::FloatLit { value, .. }) => push(&mut out, &value.to_string()),
            (Expr::JsonLit { .. }, Expr::JsonLit { parts, .. })
            | (Expr::HtmlLit { .. }, Expr::HtmlLit { parts, .. })
            | (Expr::FormatLit { .. }, Expr::FormatLit { parts, .. }) => {
                for part in parts {
                    match part {
                        LitPart::Static(text) => push(&mut out, &text),
                        hole => out.push(hole),
                    }
                }
            }
            (_, hole) => out.push(LitPart::Interp(Box::new(hole))),
        }
    }
    match (expr, &mut out[..]) {
        (Expr::JsonLit { parts, .. } | Expr::HtmlLit { parts, .. }, _) => *parts = out,
        (expr, []) => {
            let span = expr.span();
            *expr = Expr::StringLit {
                value: String::new(),
                span,
            }
        }
        (expr, [LitPart::Static(value)]) => {
            let (value, span) = (std::mem::take(value), expr.span());
            *expr = Expr::StringLit { value, span };
        }
        (Expr::FormatLit { parts, .. }, _) => *parts = out,
        _ => unreachable!("a literal with holes"),
    }
}

/// `take<T> = Int * List<T> => List<T>` as the type and the
/// constructor it stands for: `Take<T> = List<T>` and
/// `<T>(Int * List<T>) => Take<T>`. A function of any `T` that no
/// equation of the file defines, or that the file also declares for
/// one type, is a trait: the type alone, for each type to give its
/// constructor. A function giving back one of its inputs changed is
/// the message its other inputs make (`as_message`).
fn split_functions(mut items: Vec<Item>, declared: &HashSet<String>) -> Vec<Item> {
    for item in items.clone() {
        match item {
            Item::Function(f) if !f.anonymous && declared.contains(&f.name.name) => {
                items = as_message(&f, &items).unwrap_or(items);
            }
            _ => {}
        }
    }
    let defined: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) => f.sides(),
            Item::TypeDef(_) => None,
        })
        .flat_map(|(left, _)| calls(left))
        .collect();
    let given = |name: &str| {
        items
            .iter()
            .filter(|item| matches!(item, Item::Function(f) if !f.anonymous && f.name.name == name))
            .count()
    };
    let given: HashSet<String> = declared
        .iter()
        .filter(|name| given(name) > 1)
        .cloned()
        .collect();
    let mut out = Vec::new();
    for item in items {
        let func = match item {
            Item::Function(f) if !f.anonymous && declared.contains(&f.name.name) => f,
            other => {
                out.push(other);
                continue;
            }
        };
        let any = |ty: &TypeExpr| {
            let ty = match ty {
                TypeExpr::Repeat { ty, .. } => ty,
                ty => ty,
            };
            ty.simple_name()
                .is_some_and(|n| func.generic_params.iter().any(|g| g.name.name == n))
        };
        let mut inputs = func.params.iter().flat_map(|p| match &p.ty {
            TypeExpr::Product { fields, .. } => &fields[..],
            ty => std::slice::from_ref(ty),
        });
        // `contains<T> = Set<T> * T => Bool` is about sets.
        let of_any = |ty: &TypeExpr| {
            any(ty) || matches!(ty, TypeExpr::Named { generics, .. } if generics.is_empty())
        };
        let is_trait = func.body.exprs.is_empty()
            && (given.contains(&func.name.name) || !defined.contains(&func.name.name))
            && inputs.clone().any(any)
            && inputs.all(of_any);
        let built = constructed_type_expr(&func.return_ty)
            .cloned()
            .unwrap_or_else(|| func.return_ty.clone());
        let text = type_expr_canonical(&built);
        let (carried, generics) = carried(&func, &text);
        let own = TypeExpr::Named {
            name: func.name.name.clone(),
            generics,
            span: func.name.span,
        };
        out.push(Item::TypeDef(TypeDef {
            name: func.name.clone(),
            generic_params: carried,
            body: built,
            function: true,
            span: func.span,
        }));
        if !is_trait {
            out.push(Item::Function(FunctionDef {
                return_ty: rebuilt(&func.return_ty, &own),
                anonymous: true,
                ..func
            }));
        }
    }
    out
}

/// Every function called inside `expr`, by its name in the tree.
fn calls(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::MethodCall {
            receiver, method, ..
        } => {
            let mut out = calls(receiver);
            out.push(method.name.clone());
            out
        }
        Expr::Constructor { name, .. } => vec![name.name.clone()],
        _ => Vec::new(),
    }
}

/// Whether `left` applies `name` to names alone, `Int -> rest(String)`: its
/// equation gives the body.
fn is_definition(left: &Expr, name: &str) -> bool {
    let Expr::MethodCall {
        receiver,
        method,
        args,
        ..
    } = left
    else {
        return false;
    };
    let is_name = |e: &Expr| matches!(e, Expr::Ident(_));
    method.name == name
        && is_name(receiver)
        && args.iter().all(|arg| match arg {
            Expr::ProductValue { fields, .. } => fields.iter().all(is_name),
            arg => is_name(arg),
        })
}

/// `items` with `insert = Key * Map * Value => Map` told as the message
/// `Insert = Key * Value` and the command `Insert * Map => Map`, each
/// input read from the message: what the solver reads a law on a view as.
/// `None` when the function gives back none of its inputs, or when it has
/// a body or an equation that is one.
fn as_message(func: &FunctionDef, items: &[Item]) -> Option<Vec<Item>> {
    let written = |item: &Item| match item {
        Item::Function(f) => f
            .sides()
            .is_some_and(|(left, _)| is_definition(left, &func.name.name)),
        Item::TypeDef(_) => false,
    };
    if !func.body.exprs.is_empty() || items.iter().any(written) {
        return None;
    }
    let [Param {
        ty: TypeExpr::Product { fields, span },
        ..
    }] = &func.params[..]
    else {
        return None;
    };
    let built = type_expr_canonical(&func.return_ty);
    let (own, rest): (Vec<_>, Vec<_>) = fields
        .iter()
        .cloned()
        .partition(|f| type_expr_canonical(f) == built);
    let names: Option<Vec<&str>> = rest.iter().map(head).collect();
    let (names, [own]) = (names?, &own[..]) else {
        return None;
    };
    let returned = head(own)?;
    if names.contains(&returned) {
        return None;
    }
    let ident = |name: &str| Ident {
        name: name.to_string(),
        span: func.name.span,
    };
    let message = Expr::Ident(func.name.clone());
    // `Test<T> = (T) => Bool` alone is the message itself.
    let applied = items.iter().find_map(|item| match item {
        Item::TypeDef(td) if names == [td.name.name.as_str()] => {
            matches!(td.body, TypeExpr::Function { .. }).then(|| td.body.clone())
        }
        _ => None,
    });
    let is_function = applied.is_some();
    let body = match (applied, &rest[..]) {
        (Some(body), _) => body,
        (None, [one]) => one.clone(),
        (None, _) => TypeExpr::Product {
            fields: rest.clone(),
            span: *span,
        },
    };
    let text = type_expr_canonical(&body);
    let (carried, generics) = carried(func, &text);
    let named = TypeExpr::Named {
        name: func.name.name.clone(),
        generics,
        span: func.name.span,
    };
    let mut inputs = vec![named, own.clone()];
    inputs.sort_by_key(|i| head(i).map(str::to_string));
    let read = |name: &&str| match rest.len() {
        1 => message.clone(),
        _ => Expr::FieldAccess {
            receiver: Box::new(message.clone()),
            field: ident(name),
            span: func.name.span,
        },
    };
    let reads: HashMap<String, Expr> = names.iter().map(|n| (n.to_string(), read(n))).collect();
    let renamed = names
        .iter()
        .map(|n| (n.to_string(), func.name.name.clone()));
    let renamed: HashMap<_, _> = renamed.collect();
    let command = FunctionDef {
        name: ident(returned),
        params: vec![Param {
            ty: TypeExpr::Product {
                fields: inputs,
                span: *span,
            },
            span: *span,
        }],
        anonymous: true,
        ..func.clone()
    };
    let mut out = Vec::new();
    for mut item in items.iter().cloned() {
        let own = matches!(&item, Item::Function(f) if f.span == func.span);
        if own {
            out.push(Item::TypeDef(TypeDef {
                name: func.name.clone(),
                generic_params: carried.clone(),
                body: body.clone(),
                function: true,
                span: func.span,
            }));
            item = Item::Function(command.clone());
        }
        let says = match &item {
            Item::Function(f) => f
                .sides()
                .is_some_and(|(left, _)| calls(left).contains(&func.name.name)),
            Item::TypeDef(_) => false,
        };
        if own || says {
            if is_function {
                crate::ast::rename_item(&mut item, &renamed);
            } else if let Item::Function(f) = &mut item {
                for expr in &mut f.body.exprs {
                    crate::ast::replace_in(expr, &reads, &HashSet::new());
                }
            }
        }
        out.push(item);
    }
    Some(out)
}

/// The name `ty` is read by: `List` for a `List<T>`.
fn head(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The type parameters of `func` that `text` names, declared and applied.
fn carried(func: &FunctionDef, text: &str) -> (Vec<GenericParam>, Vec<TypeExpr>) {
    let named = |g: &&GenericParam| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| word == g.name.name)
    };
    let carried: Vec<GenericParam> = func
        .generic_params
        .iter()
        .filter(named)
        .map(|g| GenericParam {
            bound: None,
            ..g.clone()
        })
        .collect();
    let applied = carried
        .iter()
        .map(|g| TypeExpr::Named {
            name: g.name.name.clone(),
            generics: Vec::new(),
            span: g.span,
        })
        .collect();
    (carried, applied)
}

/// `ty` with the type it constructs replaced by `own`, its `Result`,
/// `Option` or `Future` kept.
fn rebuilt(ty: &TypeExpr, own: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() => {
            let mut generics = generics.clone();
            generics[0] = rebuilt(&generics[0], own);
            TypeExpr::Named {
                name: name.clone(),
                generics,
                span: *span,
            }
        }
        _ => own.clone(),
    }
}

/// HTML-escape a string for element text content — the parse-time
/// equivalent of the stdlib's `text()` (`packages/canon/src/web/
/// html.can`), applied when a string-literal interpolation is folded
/// statically.
fn html_encode_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// `s` as a JSON text, its quotes included.
pub fn json_encode_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
