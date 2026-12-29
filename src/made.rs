//! The core that no source writes: what the compiler derives from a shape
//! or finds from laws, built piece by piece.

use crate::ast::*;
use crate::packed::NOWHERE;

/// The mark on a passage that gives a value a name, and no more.
pub const NAMELESS: &str = "Nameless";

pub fn var(name: &str) -> Expr {
    Expr::Ident(ident(name))
}

pub fn text(value: impl Into<String>) -> Expr {
    Expr::StringLit {
        value: value.into(),
        span: NOWHERE,
    }
}

pub fn int(value: i64) -> Expr {
    Expr::IntLit {
        value,
        span: NOWHERE,
    }
}

fn ident(name: &str) -> Ident {
    let name = name.to_string();
    Ident {
        name,
        span: NOWHERE,
    }
}

fn block(expr: Expr) -> Block {
    Block {
        exprs: vec![expr],
        span: NOWHERE,
    }
}

/// `values` as what is given to one passage.
fn together(values: impl IntoIterator<Item = Expr>) -> Vec<Expr> {
    let fields: Vec<Expr> = values.into_iter().collect();
    match fields.len() {
        0 | 1 => fields,
        _ => vec![Expr::ProductValue {
            fields,
            span: NOWHERE,
        }],
    }
}

/// `Name()`, or `Name(…)` of `values`.
pub fn make(name: &str, values: impl IntoIterator<Item = Expr>) -> Expr {
    Expr::Constructor {
        name: ident(name),
        type_args: vec![],
        args: together(values),
        span: NOWHERE,
    }
}

impl Expr {
    /// The `name` of this value.
    pub fn to(self, name: &str) -> Expr {
        self.with(name, [])
    }

    /// The `name` of this value and of `rest`.
    pub fn with(self, name: &str, rest: impl IntoIterator<Item = Expr>) -> Expr {
        Expr::MethodCall {
            receiver: Box::new(self),
            method: ident(name),
            type_args: vec![],
            args: together(rest),
            piped: true,
            span: NOWHERE,
        }
    }

    pub fn told(self, arms: Vec<MatchArm>) -> Expr {
        Expr::Match {
            scrutinee: Box::new(self),
            arms,
            span: NOWHERE,
        }
    }
}

pub fn ty(name: &str) -> TypeExpr {
    of(name, vec![])
}

pub fn of(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: args,
        span: NOWHERE,
    }
}

/// What a value of the case `case` gives: `body`, a `gives`.
pub fn arm(case: TypeExpr, gives: &str, body: Expr) -> MatchArm {
    MatchArm {
        param_ty: case,
        literals: vec![],
        return_ty: Some(ty(gives)),
        body: block(body),
        span: NOWHERE,
    }
}

pub fn named(name: &str, body: TypeExpr) -> Item {
    Item::TypeDef(TypeDef {
        name: ident(name),
        generic_params: vec![],
        body,
        function: false,
        span: NOWHERE,
    })
}

/// The passage from `inputs` to `answer`.
pub fn passage(inputs: Vec<TypeExpr>, answer: TypeExpr, body: Expr) -> Item {
    let name = constructed_type_name(&answer).expect("an answer has a name");
    Item::Function(FunctionDef {
        name: ident(&name),
        generic_params: vec![],
        params: inputs,
        return_ty: answer,
        body: block(body),
        extern_wasm: None,
        span: NOWHERE,
    })
}
