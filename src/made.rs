//! The core that no source writes: what the compiler derives from a shape
//! or finds from laws, built piece by piece.

use crate::ast::*;
use crate::packed::NOWHERE;
use crate::settled::filled;
use crate::syntax::core;

pub fn var(name: &str) -> Expr {
    core::var(name, NOWHERE)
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

/// `Name()`, or `Name(…)` of `values`.
pub fn make(name: &str, values: impl IntoIterator<Item = Expr>) -> Expr {
    core::make(name, values.into_iter().collect(), NOWHERE)
}

/// What a value of `inputs` gives, as a value itself.
pub fn lambda(inputs: Vec<TypeExpr>, answer: TypeExpr, body: Expr) -> Expr {
    Expr::Lambda {
        params: core::params(inputs, NOWHERE),
        return_ty: answer,
        body: core::block(vec![body], NOWHERE),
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
        core::pipe(self, name, rest.into_iter().collect(), NOWHERE)
    }

    /// The `name` of this number and of `n`.
    pub fn by(self, name: &str, n: i64) -> Expr {
        self.with(name, [int(n)])
    }

    pub fn part(self, name: &str) -> Expr {
        core::part(self, name, NOWHERE)
    }

    /// This value, its refusals leaving.
    pub fn climbing(self) -> Expr {
        core::climbing(self, NOWHERE)
    }

    pub fn told(self, arms: Vec<MatchArm>) -> Expr {
        core::dispatch(self, arms, NOWHERE)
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

    /// `fail` or `pos`, as this `ParseStep` says.
    pub fn stepping(self, fail: Expr, pos: Expr) -> Expr {
        self.told(vec![arm(ty("ParseFail"), fail), arm(ty("ParsePos"), pos)])
    }
}

pub fn ty(name: &str) -> TypeExpr {
    of(name, vec![])
}

pub fn of(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    core::plain(name, args, NOWHERE)
}

/// All of `fields` at once.
pub fn parts(fields: Vec<TypeExpr>) -> TypeExpr {
    let mut one = core::params(fields, NOWHERE);
    one.remove(0).ty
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
    core::arm(ty, &elided_return_ty(NOWHERE), vec![body], NOWHERE)
}

/// What the text `value` gives.
pub fn arm_of(value: &str, body: Expr) -> MatchArm {
    MatchArm {
        literals: vec![ArmLiteral::Str(value.to_string())],
        ..arm(ty("String"), body)
    }
}

/// What the number `value` gives.
pub fn arm_at(value: i64, body: Expr) -> MatchArm {
    MatchArm {
        literals: vec![ArmLiteral::Int(value)],
        ..arm(ty("Int"), body)
    }
}

/// `value` read as a text.
pub fn said(value: Expr) -> Expr {
    phrase(vec![hole(value)])
}

pub fn named(name: &str, body: TypeExpr) -> Item {
    Item::TypeDef(TypeDef {
        name: core::ident(name, NOWHERE),
        generic_params: vec![],
        body,
        function: false,
        span: NOWHERE,
    })
}

/// The same declaration with `body`.
pub fn bodied(head: &FunctionDef, body: Expr) -> Item {
    let body = core::block(vec![body], NOWHERE);
    Item::Function(FunctionDef {
        body,
        ..head.clone()
    })
}

/// The passage from `inputs` to `answer`.
pub fn passage(inputs: Vec<TypeExpr>, answer: TypeExpr, body: Expr) -> Item {
    let name = constructed_type_name(&answer).expect("an answer has a name");
    Item::Function(FunctionDef {
        receiver: None,
        name: core::ident(&name, NOWHERE),
        generic_params: vec![],
        params: core::params(inputs, NOWHERE),
        return_ty: answer,
        body: core::block(vec![body], NOWHERE),
        extern_wasm: None,
        anonymous: true,
        span: NOWHERE,
    })
}
