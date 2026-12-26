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
pub fn make(name: &str, values: Vec<Expr>) -> Expr {
    core::make(name, values, NOWHERE)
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
        self.with(name, vec![])
    }

    /// The `name` of this value and of `rest`.
    pub fn with(self, name: &str, rest: Vec<Expr>) -> Expr {
        core::pipe(self, name, rest, NOWHERE)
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
}

pub fn ty(name: &str) -> TypeExpr {
    of(name, vec![])
}

pub fn of(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    core::plain(name, args, NOWHERE)
}

pub fn twice(ty: TypeExpr) -> TypeExpr {
    TypeExpr::Repeat {
        ty: Box::new(ty),
        count: 2,
        span: NOWHERE,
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

pub fn named(name: &str, body: TypeExpr) -> Item {
    Item::TypeDef(TypeDef {
        name: core::ident(name, NOWHERE),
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
