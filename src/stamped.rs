//! The copies a program needs of what is written with letters, asked of
//! `canonc` (`canonc/src/stamped/`): it reads the program packed and gives it
//! back with a type under each letter and the names several modules declare
//! told apart, the copies on their own, and what was wrong.

use crate::ast::*;
use crate::checker::ruled::{placed, written};
use crate::codegen::is_wired;
use crate::error::CanonError;
use crate::packed::packed_items;
use crate::reading::{sheets, unbound};
use std::collections::HashSet;

/// Spelled in every message on a condition that a type does not meet: what
/// the checker says of the copy is a consequence.
pub const UNSATISFIED: &str = "satisfy";

/// `module`, whose own items start at `start`, as `canonc` hands it from one
/// phase to the next: a copy of each passage and type written with letters
/// for each use of it ahead of its items, without what they repeat. `files`
/// says which file of `cargo` each item is of. Gives what is wrong too, and
/// the text of what each example gives.
pub fn expand(
    module: &mut Module,
    start: usize,
    files: &[String],
    [homes, spellings]: [&str; 2],
) -> (String, Vec<CanonError>, String) {
    for item in &mut module.items {
        if let Item::Function(f) = item {
            f.body.exprs.iter_mut().for_each(ordered);
        }
    }
    let lines = module.items.iter().enumerate();
    let lines = lines.map(|(n, item)| line(item, n >= start));
    let lines = lines.collect::<Vec<_>>().join("\n");
    let asked = module.items.iter().map(|item| match item {
        Item::Function(f) => Item::Function(written(f.clone())),
        item => item.clone(),
    });
    let question = packed_items(&asked.collect::<Vec<_>>())
        .map(|items| sheets([&lines[..], &items, &files.join("\n"), homes, spellings]));
    let answer = question.and_then(|question| crate::codegen::canonc::said("stamped", question));
    let answer = answer.unwrap_or_default();
    let [faults, roster, items, shown] = unbound(&answer)[..] else {
        let message = "the compiler stopped on what this program writes with letters";
        let error = CanonError::CheckError {
            message: message.to_string(),
            span: module.span,
        };
        return (String::new(), vec![error], String::new());
    };
    let mut errors = placed(module, faults);
    let mut seen = HashSet::new();
    errors.retain(|e| seen.insert((e.message().to_string(), *e.span())));
    (sheets([roster, items]), errors, shown.to_string())
}

/// What `canonc` is told of an item beside what it says: whether it is a
/// binding, an example, a law or none of them (`b`, `x`, `l`, `o`), of the
/// library (`c`), of the program itself (`w`), a capability (`i`), and named
/// as an operation is (`f`). A binding has its name, its path, and what the
/// generator knows it by.
fn line(item: &Item, is_own: bool) -> String {
    let is_library = crate::loader::is_library(item.span().file);
    let flag = |is: bool, flag: char| if is { flag } else { '-' };
    let (kind, is_capability, is_operation) = match item {
        Item::TypeDef(t) => ('o', crate::checker::is_capability(t), t.function),
        Item::Function(f) if f.is_law() => ('l', false, false),
        Item::Function(f) if f.sides().is_some() => ('x', false, false),
        Item::Function(f) if f.extern_wasm.is_some() => ('b', false, false),
        Item::Function(_) => ('o', false, false),
    };
    let mut line = String::from(kind);
    line.push(flag(is_library, 'c'));
    line.push(flag(is_own, 'w'));
    line.push(flag(is_capability, 'i'));
    line.push(flag(is_operation, 'f'));
    if let Item::Function(f) = item {
        if let Some(ExternWasm { path, .. }) = &f.extern_wasm {
            let short = match path.find('#') {
                Some(at) if is_wired(f) => &path[at..],
                _ => path,
            };
            line += &format!(" {} {path} {short}", f.name.name);
        }
    }
    line
}

/// Puts the arms of each dispatch in the order they are packed in.
fn ordered(e: &mut Expr) {
    if let Expr::Match { arms, .. } = e {
        arms.sort_by_key(|arm| arm.rank());
    }
    within(e).into_iter().for_each(ordered);
}
