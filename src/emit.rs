//! The core written as text, one expression a line.

use crate::ast::*;
use crate::error::Result;
use crate::lexer::Scanner;
use crate::parser::Parser;

/// `text` read as the core and written again.
pub fn rewritten(text: &str) -> Result<String> {
    let tokens = Scanner::new(text).scan_tokens()?;
    Ok(emit_module(&Parser::surface(tokens).parse()?))
}

pub fn emit_module(module: &Module) -> String {
    let imports = module.imports.iter();
    let mut out: String = imports
        .map(|i| format!("{} <- {}\n", i.name.name, i.path))
        .collect();
    for item in &module.items {
        out += &format!("\n{}\n", emit_item(item));
    }
    out
}

pub fn emit_item(item: &Item) -> String {
    match item {
        Item::TypeDef(t) => {
            let letters = emit_generic_params(&t.generic_params);
            format!("{}{letters} = {}", t.name.name, emit_type_expr(&t.body))
        }
        Item::Function(f) => match f.sides() {
            Some((left, right)) => format!("{} = {}", emit_expr(left), emit_expr(right)),
            None => emit_function(f),
        },
    }
}

fn emit_function(func: &FunctionDef) -> String {
    let letters = emit_generic_params(&func.generic_params);
    let given = match (
        func.anonymous && func.generic_params.is_empty(),
        &func.params[..],
    ) {
        (true, []) => "Unit".to_string(),
        (true, [p]) if starts_bare(&p.ty) => emit_type_expr(&p.ty),
        (false, [p]) if !func.anonymous && func.extern_wasm.is_none() && is_function(func) => {
            emit_type_expr(&p.ty)
        }
        _ => format!("({})", emit_fn_params(func)),
    };
    let given = match func.anonymous {
        true => format!("{letters}{given}"),
        false => format!("{}{letters} = {given}", func.name.name),
    };
    let head = format!("{given} => {}", emit_type_expr(&func.return_ty));
    if func.extern_wasm.is_some() || func.body.exprs.is_empty() {
        return head;
    }
    let lines = func.body.exprs.iter();
    let lines: String = lines.map(|e| format!("    {}\n", emit_expr(e))).collect();
    format!("{head} {{\n{lines}}}")
}

/// Whether `func` is declared as a function, `take<T> = Int * List<T> =>
/// List<T>`: named after another type than the one it gives.
fn is_function(func: &FunctionDef) -> bool {
    func.receiver.is_none()
        && func.params.len() == 1
        && func.name.name.starts_with(char::is_lowercase)
        && func.name.name != "main"
}

/// Whether a type starts with a name that carries no `<…>`, which would
/// read as the declaration's own parameters.
fn starts_bare(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Named { generics, .. } => generics.is_empty(),
        TypeExpr::Product { fields, .. } => fields.first().is_some_and(starts_bare),
        TypeExpr::Union { variants, .. } => variants.first().is_some_and(starts_bare),
        TypeExpr::Repeat { ty, .. } => starts_bare(ty),
        _ => false,
    }
}

fn emit_fn_params(func: &FunctionDef) -> String {
    match &func.receiver {
        Some(recv) if !is_type_name(&func.name.name) && func.name.name != "main" => {
            let rest = func.params.iter().map(|p| emit_type_expr(&p.ty));
            let all: Vec<_> = [recv.name.clone()].into_iter().chain(rest).collect();
            all.join(" * ")
        }
        _ => emit_param_list(&func.params),
    }
}

fn emit_param_list(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| emit_type_expr(&p.ty))
        .collect::<Vec<_>>()
        .join(", ")
}

fn emit_generic_params(params: &[GenericParam]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = params
        .iter()
        .map(|p| match &p.bound {
            Some(b) => format!("{}: {}", p.name.name, emit_type_expr(b)),
            None => p.name.name.clone(),
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

pub(crate) fn emit_type_expr(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                name.clone()
            } else {
                let gs: Vec<String> = generics.iter().map(emit_type_expr).collect();
                format!("{}<{}>", name, gs.join(", "))
            }
        }
        TypeExpr::Union { variants, .. } => variants
            .iter()
            .map(emit_type_expr)
            .collect::<Vec<_>>()
            .join(" + "),
        TypeExpr::Product { fields, .. } => fields
            .iter()
            .map(emit_type_in_product)
            .collect::<Vec<_>>()
            .join(" * "),
        TypeExpr::Repeat { ty, count, .. } => {
            format!("{}^{}", emit_type_in_postfix(ty), count)
        }
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            ..
        } => {
            let g = emit_generic_params(generic_params);
            let ps = if params.is_empty() {
                String::new()
            } else if params.len() == 1 {
                emit_type_expr(&params[0])
            } else {
                params
                    .iter()
                    .map(emit_type_in_product)
                    .collect::<Vec<_>>()
                    .join(" * ")
            };
            format!("{}({}) => {}", g, ps, emit_type_expr(return_ty))
        }
    }
}

/// Wraps unions and function types in parens when they appear inside a product.
fn emit_type_in_product(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Union { .. } | TypeExpr::Function { .. } => {
            format!("({})", emit_type_expr(ty))
        }
        _ => emit_type_expr(ty),
    }
}

/// Wraps compound types in parens when they appear before `^N`.
fn emit_type_in_postfix(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Union { .. } | TypeExpr::Product { .. } | TypeExpr::Function { .. } => {
            format!("({})", emit_type_expr(ty))
        }
        _ => emit_type_expr(ty),
    }
}

pub fn emit_expr(expr: &Expr) -> String {
    let list = |exprs: &[Expr], by: &str| {
        let each: Vec<_> = exprs.iter().map(emit_expr).collect();
        each.join(by)
    };
    let hole = |e: &Expr| format!("{{{}}}", emit_expr(e));
    match expr {
        Expr::Ident(id) => id.name.clone(),
        Expr::StringLit { value, .. } => format!("\"{}\"", escape_string(value)),
        // The core has no sign before a number.
        Expr::IntLit { value, .. } if *value < 0 => {
            format!("0 -> difference({})", value.unsigned_abs())
        }
        Expr::IntLit { value, .. } => value.to_string(),
        Expr::FloatLit { value, .. } if *value < 0.0 => {
            format!("0.0 -> difference({})", format_float(-value))
        }
        Expr::FloatLit { value, .. } => format_float(*value),
        Expr::Constructor {
            name,
            type_args,
            args,
            ..
        } => {
            let letters = emit_type_args(type_args);
            format!("{}{letters}({})", name.name, list(args, ", "))
        }
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            let given = emit_param_list(params);
            let body = list(&body.exprs, " ");
            format!("({given}) => {} {{ {body} }}", emit_type_expr(return_ty))
        }
        Expr::ProductValue { fields, .. } => list(fields, " * "),
        Expr::FieldAccess {
            receiver, field, ..
        } => format!("{}.{}", emit_expr(receiver), field.name),
        Expr::JsonLit { parts, .. } => {
            let parts = parts.iter().map(|p| match p {
                JsonLitPart::Static(s) => s.clone(),
                JsonLitPart::Interp(e) => emit_expr(e),
            });
            parts.collect()
        }
        Expr::HtmlLit { parts, .. } => {
            let parts = parts.iter().map(|p| match p {
                HtmlLitPart::Static(s) => s.replace('{', "{{").replace('}', "}}"),
                HtmlLitPart::Interp(e) => hole(e),
            });
            parts.collect()
        }
        Expr::FormatLit { parts, .. } => {
            let parts = parts.iter().map(|p| match p {
                FormatLitPart::Static(s) => escape_fmt_static(s),
                FormatLitPart::Interp(e) => hole(e),
            });
            format!("`{}`", parts.collect::<String>())
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            piped,
            ..
        } => {
            let (from, name) = (emit_expr(receiver), &method.name);
            let to = emit_type_args(type_args);
            let builtin = builtin_pipe_name(name);
            match &args[..] {
                // A resource's method, called as its binding names it.
                args if !piped && !is_type_name(name) && builtin == name => {
                    format!("{from}.{name}{to}({})", list(args, ", "))
                }
                [] => format!("{from} -> {name}{to}"),
                args => format!("{from} -> {name}{to}({})", list(args, ", ")),
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            let mut arms: Vec<_> = arms.iter().collect();
            arms.sort_by_key(|arm| arm_sort_key(arm));
            let arms = arms.iter().map(|arm| emit_arm(arm));
            format!("{} -> ({})", emit_expr(scrutinee), arms.collect::<String>())
        }
        Expr::Try { inner, .. } => format!("{}?", emit_expr(inner)),
        Expr::Await { inner, .. } => emit_expr(inner),
    }
}

fn emit_type_args(args: &[TypeExpr]) -> String {
    let args: Vec<_> = args.iter().map(emit_type_expr).collect();
    match &args[..] {
        [] => String::new(),
        _ => format!("<{}>", args.join(", ")),
    }
}

fn emit_arm(arm: &MatchArm) -> String {
    let literals = arm.literals.iter().map(|literal| match literal {
        ArmLiteral::Str(s) => format!("\"{}\"", escape_string(s)),
        ArmLiteral::Int(v) => v.to_string(),
    });
    let pattern = match arm.literals.is_empty() {
        true => emit_type_expr(&arm.param_ty),
        false => literals.collect::<Vec<_>>().join(" + "),
    };
    let gives = match is_elided_return_ty(&arm.return_ty) {
        true => String::new(),
        false => format!(" => {}", emit_type_expr(&arm.return_ty)),
    };
    let body: Vec<_> = arm.body.exprs.iter().map(emit_expr).collect();
    format!("* {pattern}{gives} {{ {} }}", body.join(" "))
}

/// Literal arms come first, the arm for any other value last, and the
/// arms of a union in the order of its cases.
fn arm_sort_key(arm: &MatchArm) -> (bool, String) {
    match arm.literals.is_empty() {
        true => (true, emit_type_expr(&arm.param_ty)),
        false => (false, String::new()),
    }
}

/// A format string's text, its delimiter, backslashes and braces escaped,
/// and its control characters as the lexer reads them.
fn escape_fmt_static(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Other control characters use the lexer's `\uNNNN` escape
            // so the round-trip stays lossless.
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn format_float(value: f64) -> String {
    let s = value.to_string();
    if s.contains('.') {
        s
    } else {
        format!("{}.0", s)
    }
}
