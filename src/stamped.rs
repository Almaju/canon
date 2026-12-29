//! The copies a program needs of what is written with letters, asked of
//! `canonc` (`canonc/src/stamped/`): it reads the program packed and gives it
//! back with a type under each letter and the names several modules declare
//! told apart, the copies on their own, and what was wrong.

use crate::ast::*;
use crate::checker::ruled::{placed, written};
use crate::loader::Home;
use crate::packed::packed_items;
use crate::reading::{sheets, unbound, Fault};
use std::collections::HashSet;

/// Spelled in every message on a condition that a type does not meet: what
/// the checker says of the copy is a consequence.
pub const UNSATISFIED: &str = "satisfy";

/// `module`, whose own items start at `start`, as `canonc` hands it from one
/// phase to the next: a copy of each passage and type written with letters
/// for each use of it ahead of its items, without what they repeat. `files`
/// says which file of `cargo` each item is of, and the interface that this
/// one binds. Gives what is wrong too, and
/// the text of what each example gives.
pub fn expand(
    module: &mut Module,
    start: usize,
    files: &[Home],
    [homes, spellings]: [&str; 2],
) -> (String, Vec<Fault>, String) {
    for item in &mut module.items {
        if let Item::Function(f) = item {
            f.body.iter_mut().for_each(ordered);
        }
    }
    let lines = module.items.iter().zip(files).enumerate();
    let lines = lines.map(|(n, (item, (_, urn)))| line(item, n >= start) + " " + urn);
    let lines = lines.collect::<Vec<_>>().join("\n");
    let asked = module.items.iter().cloned().map(written);
    let berths: Vec<&str> = files.iter().map(|(berth, _)| &berth[..]).collect();
    let question = packed_items(&asked.collect::<Vec<_>>())
        .map(|items| sheets([&lines[..], &items, &berths.join("\n"), homes, spellings]));
    let answer = question.and_then(|question| crate::codegen::canonc::said("stamped", question));
    let answer = answer.unwrap_or_default();
    let [faults, roster, items, shown] = unbound(&answer)[..] else {
        let message = "the compiler stopped on what this program writes with letters";
        return (String::new(), vec![Fault::of_all(message)], String::new());
    };
    let mut errors = placed(module, faults);
    let mut seen = HashSet::new();
    errors.retain(|e| seen.insert((e.message.clone(), e.at, e.path.clone())));
    (sheets([roster, items]), errors, shown.to_string())
}

/// What `canonc` is told of an item beside what it says: whether it is an
/// example, a law or none of them (`x`, `l`, `o`), of the library (`c`), of
/// the program itself (`w`), and named as an operation is (`f`).
fn line(item: &Item, is_own: bool) -> String {
    let (kind, is_operation) = match item {
        Item::TypeDef(t) => ('o', t.function),
        Item::Function(f) if f.is_law() => ('l', false),
        Item::Function(f) if f.sides().is_some() => ('x', false),
        Item::Function(_) => ('o', false),
    };
    let flag = |is: bool, flag: char| if is { flag } else { '-' };
    let library = flag(crate::loader::is_library(item.at().file), 'c');
    let own = flag(is_own, 'w');
    let operation = flag(is_operation, 'f');
    format!("{kind}{library}{own}-{operation}")
}

/// Puts the arms of each dispatch in the order they are packed in.
fn ordered(e: &mut Expr) {
    if let Expr::Match { arms, .. } = e {
        arms.sort_by_key(|arm| arm.rank());
    }
    within(e).into_iter().for_each(ordered);
}
