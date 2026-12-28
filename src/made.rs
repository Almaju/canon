//! The core that no source writes: what the compiler derives from a shape
//! or finds from laws, built piece by piece.

use crate::ast::*;
use crate::packed::NOWHERE;
use crate::settled::filled;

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

/// What a value of `inputs` gives, as a value itself.
pub fn lambda(inputs: Vec<TypeExpr>, answer: TypeExpr, body: Expr) -> Expr {
    Expr::Lambda {
        params: params(inputs),
        return_ty: answer,
        body: block(body),
        span: NOWHERE,
    }
}

/// A text with holes.
pub fn phrase(parts: Vec<LitPart>) -> Expr {
    filled(Expr::FormatLit {
        parts,
        span: NOWHERE,
    })
}

/// A JSON object, each key with its value.
pub fn object(members: Vec<(String, Expr)>) -> Expr {
    let mut parts = vec![raw("{")];
    for (i, (key, value)) in members.into_iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        let key = crate::settled::json_encode_string(&key);
        parts.push(raw(&format!("{comma}{key}:")));
        parts.push(hole(value));
    }
    parts.push(raw("}"));
    filled(Expr::JsonLit {
        parts,
        span: NOWHERE,
    })
}

pub fn raw(text: &str) -> LitPart {
    LitPart::Static(text.to_string())
}

pub fn hole(value: Expr) -> LitPart {
    LitPart::Interp(Box::new(value))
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

    /// The `name` of this number and of `n`.
    pub fn by(self, name: &str, n: i64) -> Expr {
        self.with(name, [int(n)])
    }

    pub fn part(self, name: &str) -> Expr {
        Expr::FieldAccess {
            receiver: Box::new(self),
            field: ident(name),
            span: NOWHERE,
        }
    }

    /// This value, its refusals leaving.
    pub fn climbing(self) -> Expr {
        Expr::Try {
            inner: Box::new(self),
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

    /// `no` or `yes`, as this `Bool` says.
    pub fn choosing(self, no: Expr, yes: Expr) -> Expr {
        self.told(vec![arm(ty("False"), no), arm(ty("True"), yes)])
    }

    /// `none` if this is missing, or `some`, which speaks of the `held`.
    pub fn holding(self, held: TypeExpr, none: Expr, some: Expr) -> Expr {
        let some = arm(of("Some", vec![held]), some);
        self.told(vec![arm(ty("None"), none), some])
    }

    /// `err` if this is a `refusal`, or `ok`, which speaks of the `held`.
    pub fn reading(self, refusal: &str, held: &str, err: Expr, ok: Expr) -> Expr {
        let refused = arm(of("Err", vec![ty(refusal)]), err);
        self.told(vec![refused, arm(of("Ok", vec![ty(held)]), ok)])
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

/// All of `fields` at once.
pub fn parts(mut fields: Vec<TypeExpr>) -> TypeExpr {
    match fields.len() {
        0 => ty("Unit"),
        1 => fields.remove(0),
        _ => TypeExpr::Product {
            fields,
            span: NOWHERE,
        },
    }
}

/// The inputs of a header as the one parameter of an arrow.
fn params(inputs: Vec<TypeExpr>) -> Vec<Param> {
    vec![Param {
        ty: parts(inputs),
        span: NOWHERE,
    }]
}

/// `count` values of `ty`.
pub fn times(ty: TypeExpr, count: usize) -> TypeExpr {
    match count {
        1 => ty,
        _ => TypeExpr::Repeat {
            ty: Box::new(ty),
            count: count as u64,
            span: NOWHERE,
        },
    }
}

/// What a value of the case `ty` gives.
pub fn arm(ty: TypeExpr, body: Expr) -> MatchArm {
    MatchArm {
        param_ty: ty,
        literals: vec![],
        return_ty: elided_return_ty(NOWHERE),
        body: block(body),
        span: NOWHERE,
    }
}

/// What the text `value` gives.
pub fn arm_of(value: &str, body: Expr) -> MatchArm {
    MatchArm {
        literals: vec![ArmLiteral::Str(value.to_string())],
        ..arm(ty("String"), body)
    }
}

/// `value` read as a text.
pub fn said(value: Expr) -> Expr {
    phrase(vec![hole(value)])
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
        receiver: None,
        name: ident(&name),
        generic_params: vec![],
        params: params(inputs),
        return_ty: answer,
        body: block(body),
        extern_wasm: None,
        anonymous: true,
        span: NOWHERE,
    })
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
