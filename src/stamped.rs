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

/// What `canonc` makes of a loaded program.
#[derive(Default)]
pub struct Stamped {
    /// The program as it hands it from one phase to the next.
    pub roster: String,
    pub faults: Vec<Fault>,
    /// The text of what each example gives, where that has one, packed.
    pub shown: String,
    /// Where it starts: `r` for a `Run`, `h` for a server, `p` for a page.
    pub worlds: String,
}

/// `module`, whose own items start at `start`, as `canonc` hands it from one
/// phase to the next: a copy of each passage and type written with letters
/// for each use of it ahead of its items, without what they repeat. `files`
/// says which file of `cargo` each item is of, and the interface that this
/// one binds.
pub fn expand(
    module: &Module,
    start: usize,
    files: &[Home],
    [homes, spellings]: [&str; 2],
) -> Stamped {
    let lines = module.items.iter().zip(files).enumerate();
    let lines = lines.map(|(n, (item, (_, urn)))| line(item, n >= start) + " " + urn);
    let lines = lines.collect::<Vec<_>>().join("\n");
    let asked = module.items.iter().cloned().map(written);
    let berths: Vec<&str> = files.iter().map(|(berth, _)| &berth[..]).collect();
    let question = packed_items(&asked.collect::<Vec<_>>())
        .map(|items| sheets([&lines[..], &items, &berths.join("\n"), homes, spellings]));
    let answer = question.and_then(|question| crate::codegen::canonc::said("stamped", question));
    let answer = answer.unwrap_or_default();
    let [faults, roster, items, shown, worlds] = unbound(&answer)[..] else {
        let message = "the compiler stopped on what this program writes with letters";
        return Stamped {
            faults: vec![Fault::of_all(message)],
            ..Stamped::default()
        };
    };
    let mut errors = placed(module, faults);
    let mut seen = HashSet::new();
    errors.retain(|e| seen.insert((e.message.clone(), e.at, e.path.clone())));
    Stamped {
        roster: sheets([roster, items]),
        faults: errors,
        shown: shown.to_string(),
        worlds: worlds.to_string(),
    }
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
