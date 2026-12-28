//! The core tree, built from short words, and the names the compiler
//! knows its own types and operations by.

use super::types::Ty;
use crate::ast::{self, Block, Expr, GenericParam, Ident, MatchArm, Param, TypeExpr};
use crate::error::Span;

/// What the source calls each thing, and what the compiler does.
const NAMES: [(&str, &str); 32] = [
    ("Above", "Gt"),
    ("Added", "Add"),
    ("AtLeast", "Ge"),
    ("AtMost", "Le"),
    ("Below", "Lt"),
    ("Both", "And"),
    ("Clock", "SystemClock"),
    ("Different", "Ne"),
    ("Disk", "Preopens"),
    ("Either", "Or"),
    ("Err_", "Err"),
    ("Errors", "Stderr"),
    ("Filtered", "Filter"),
    ("Input", "Stdin"),
    ("Inserted", "Insert"),
    ("Network", "IpNameLookup"),
    ("None_", "None"),
    ("Nothing", "Unit"),
    ("Ok_", "Ok"),
    ("Opposite", "Not"),
    ("Option_", "Option"),
    ("Order", "Ord"),
    ("Output", "Stdout"),
    ("Removed", "Remove"),
    ("Result_", "Result"),
    ("Reversed", "Reverse"),
    ("Same", "Eq"),
    ("Skipped", "Skip"),
    ("Some_", "Some"),
    ("Sorted", "Sort"),
    ("Taken", "Take"),
    ("Text", "String"),
];

/// The operations a sign stands for: `A < B` is whether A is `Below` B.
pub const SIGNS: [&str; 9] = [
    "Above",
    "AtLeast",
    "AtMost",
    "Below",
    "Both",
    "Different",
    "Either",
    "Opposite",
    "Same",
];

/// The compiler's name for a type; a program's own `Eq` takes the place
/// that `Same` leaves.
pub fn name(written: &str) -> String {
    match written {
        "Order" | "Ord" => written.to_string(),
        _ => swapped(written).to_string(),
    }
}

/// The source's name for what the compiler calls `core`.
pub fn written(core: &str) -> &str {
    match core {
        "Order" => core,
        _ => swapped(core),
    }
}

fn swapped(name: &str) -> &str {
    let known = NAMES
        .iter()
        .find(|(new, core)| *new == name || *core == name);
    match known {
        Some((new, core)) if *new == name => core,
        Some((new, _)) => new,
        None => name,
    }
}

/// The name of an operation behind a `->`: `sum`, or a type's.
pub fn method(written: &str) -> String {
    let core = name(written);
    match ast::is_builtin_pipe_vocabulary(&core) {
        true => ast::lowercased(&core),
        false => core,
    }
}

pub fn ident(name: &str, span: Span) -> Ident {
    let name = name.to_string();
    Ident { name, span }
}

pub fn var(name: &str, span: Span) -> Expr {
    Expr::Ident(ident(name, span))
}

pub fn plain(name: &str, generics: Vec<TypeExpr>, span: Span) -> TypeExpr {
    let name = name.to_string();
    TypeExpr::Named {
        name,
        generics,
        span,
    }
}

/// The core type of `ty`: what may be missing is an `Option`, what may be
/// refused a `Result`, `refused` naming its refusals.
pub fn typed(ty: &Ty, span: Span, refused: &dyn Fn(&[Ty]) -> Ty) -> TypeExpr {
    let core = |t: &Ty| typed(t, span, refused);
    let all = |of: &[Ty]| of.iter().map(core).collect::<Vec<_>>();
    match ty {
        Ty::Named(n, args) => plain(&name(n), all(args), span),
        Ty::Nothing => plain("Unit", vec![], span),
        Ty::Or(answers) => {
            let (main, missing, refusals) = sides(answers);
            let mut out = core(&main);
            if missing {
                out = plain("Option", vec![out], span);
            }
            match refusals.is_empty() {
                true => out,
                false => plain("Result", vec![out, core(&refused(&refusals))], span),
            }
        }
        Ty::Choice(cases) => TypeExpr::Union {
            variants: all(cases),
            span,
        },
        Ty::And(parts) => TypeExpr::Product {
            fields: repeated(parts, span, &core),
            span,
        },
        Ty::To(a, b) => {
            let inputs = match &**a {
                Ty::And(parts) => {
                    let mut fields = repeated(parts, span, &core);
                    fields.sort_by_key(|f| f.simple_name().map(str::to_string));
                    vec![TypeExpr::Product { fields, span }]
                }
                a => vec![core(a)],
            };
            TypeExpr::Function {
                generic_params: vec![],
                params: inputs,
                return_ty: Box::new(core(b)),
                span,
            }
        }
        Ty::Unknown => plain("Unit", vec![], span),
    }
}

/// `Int & Int` is `Int^2`.
fn repeated(parts: &[Ty], span: Span, core: &dyn Fn(&Ty) -> TypeExpr) -> Vec<TypeExpr> {
    let mut out: Vec<(&Ty, u64)> = Vec::new();
    for part in parts {
        match out.iter_mut().find(|(ty, _)| *ty == part) {
            Some((_, count)) => *count += 1,
            None => out.push((part, 1)),
        }
    }
    let field = |(ty, count): (&Ty, u64)| match count {
        1 => core(ty),
        _ => TypeExpr::Repeat {
            ty: Box::new(core(ty)),
            count,
            span,
        },
    };
    out.into_iter().map(field).collect()
}

/// The answer asked for, whether it may be missing, and its refusals.
pub fn sides(answers: &[Ty]) -> (Ty, bool, Vec<Ty>) {
    let (main, rest) = answers.split_first().expect("a choice has an answer");
    let missing = rest.contains(&Ty::Nothing);
    let refusals = rest.iter().filter(|t| **t != Ty::Nothing);
    (main.clone(), missing, refusals.cloned().collect())
}

pub fn pipe(value: Expr, to: &str, rest: Vec<Expr>, span: Span) -> Expr {
    let args = match rest.len() {
        0 | 1 => rest,
        _ => vec![Expr::ProductValue { fields: rest, span }],
    };
    Expr::MethodCall {
        receiver: Box::new(value),
        method: ident(to, span),
        type_args: vec![],
        args,
        piped: true,
        span,
    }
}

pub fn make(name: &str, values: Vec<Expr>, span: Span) -> Expr {
    let args = match values.len() {
        0 | 1 => values,
        _ => vec![Expr::ProductValue {
            fields: values,
            span,
        }],
    };
    Expr::Constructor {
        name: ident(name, span),
        type_args: vec![],
        args,
        span,
    }
}

/// The number `value`: the core has no sign before one.
pub fn number(value: i64, span: Span) -> Expr {
    let of = |value| Expr::IntLit { value, span };
    match value {
        0.. => of(value),
        _ => {
            let most = value.max(-i64::MAX);
            let less = pipe(of(0), "difference", vec![of(-most)], span);
            match value - most {
                0 => less,
                rest => pipe(less, "difference", vec![of(-rest)], span),
            }
        }
    }
}

pub fn float(value: f64, span: Span) -> Expr {
    let of = |value| Expr::FloatLit { value, span };
    match value.is_sign_negative() {
        true => pipe(of(0.0), "difference", vec![of(-value)], span),
        false => of(value),
    }
}

pub fn part(of: Expr, name: &str, span: Span) -> Expr {
    Expr::FieldAccess {
        receiver: Box::new(of),
        field: ident(name, span),
        span,
    }
}

pub fn climbing(inner: Expr, span: Span) -> Expr {
    Expr::Try {
        inner: Box::new(inner),
        exits: vec![],
        converted: vec![],
        span,
    }
}

pub fn arm(param_ty: TypeExpr, return_ty: &TypeExpr, body: Vec<Expr>, span: Span) -> MatchArm {
    MatchArm {
        param_ty,
        literals: vec![],
        return_ty: return_ty.clone(),
        body: block(body, span),
        span,
    }
}

pub fn dispatch(scrutinee: Expr, arms: Vec<MatchArm>, span: Span) -> Expr {
    Expr::Match {
        scrutinee: Box::new(scrutinee),
        arms,
        span,
    }
}

/// `value`, its arms answering a `ty`.
pub fn answering(mut value: Expr, ty: &TypeExpr) -> Expr {
    if let Expr::Match { arms, .. } = &mut value {
        for arm in arms {
            arm.return_ty = ty.clone();
            if let Some(last) = arm.body.exprs.pop() {
                arm.body.exprs.push(answering(last, ty));
            }
        }
    }
    value
}

pub fn block(exprs: Vec<Expr>, span: Span) -> Block {
    Block { exprs, span }
}

/// The inputs of a header as the one parameter of an arrow.
pub fn params(mut inputs: Vec<TypeExpr>, span: Span) -> Vec<Param> {
    let ty = match inputs.len() {
        0 => plain("Unit", vec![], span),
        1 => inputs.remove(0),
        _ => TypeExpr::Product {
            fields: inputs,
            span,
        },
    };
    vec![Param { ty, span }]
}

pub fn letter(name: &str, bound: Option<TypeExpr>, span: Span) -> GenericParam {
    GenericParam {
        name: ident(name, span),
        bound,
        span,
    }
}
