//! The solver of the laws that `src/laws.rs` reads. An unsupported or
//! underdetermined specification must never turn into a default body.
use crate::ast::{Item, TypeDef, TypeExpr};
use crate::made::{of, ty};
use std::collections::BTreeMap;

mod finite;
pub mod grammar;
mod induct;
pub mod lists;
pub mod number;
mod proof;
mod search;
mod trial;
pub mod view;
pub mod words;

/// The types of a file, by name.
pub type Defs = BTreeMap<String, TypeDef>;

/// The name of a type, without what it holds.
pub fn stem(ty: &TypeExpr) -> &str {
    match ty {
        TypeExpr::Named { name, .. } => name,
        _ => "",
    }
}

/// What a type holds.
pub fn held(ty: &TypeExpr) -> &[TypeExpr] {
    match ty {
        TypeExpr::Named { generics, .. } => generics,
        _ => &[],
    }
}

/// A declared type with its own letters.
pub fn full(def: &TypeDef) -> TypeExpr {
    let letters = def.generic_params.iter().map(|p| ty(&p.name.name));
    of(&def.name.name, letters.collect())
}

/// The same declaration for any `letters`.
fn over(letters: &[&str], mut item: Item) -> Item {
    let letter = |name: &&str| crate::syntax::core::letter(name, None, crate::packed::NOWHERE);
    let letters = letters.iter().map(letter);
    match &mut item {
        Item::TypeDef(def) => def.generic_params = letters.collect(),
        Item::Function(f) => f.generic_params = letters.collect(),
    }
    item
}

/// Bytes as runs that follow each other.
pub fn runs(set: &[u8]) -> Vec<(u8, u8)> {
    grammar::runs(&set.iter().copied().collect())
}

/// Bytes as a message names them, inside a format string.
pub fn wanted(set: &[u8]) -> String {
    grammar::wanted(&[set.iter().copied().collect()], false)
}
