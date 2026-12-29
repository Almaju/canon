//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::reading::{sheets, unbound, Fault, Origin};
use crate::stamped::LAW;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// The question put to `canonc` for a file whose laws wait for a body.
/// `leads` has a line for it, then one for each file that says what a type
/// they lead to is, behind the names of those types; `near` is what a file
/// declares, packed.
pub fn question(leads: &str, near: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let each = leads.lines().filter_map(|line| line.split_once(':'));
    let each = each.filter_map(|(names, berth)| Some(sheets([names, &near(berth)?])));
    (!leads.is_empty()).then(|| each.collect())
}

/// What the answer to `question` is kept under.
pub fn key(question: &str) -> String {
    let mut hasher = DefaultHasher::new();
    question.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// What the solver makes of a file.
pub struct Answered {
    /// What it declares, packed, with the bodies that were found, or as
    /// written, then its laws over the types each names, which the checker
    /// reads like any other declaration.
    pub items: String,
    /// Where each comes from, for `stamped::Block`.
    pub lines: String,
    /// Why no body follows from the laws.
    pub refusal: Option<Fault>,
}

impl Answered {
    /// The types that were found.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let lines = self.lines.lines().filter_map(|line| line.split_once(' '));
        let names = lines.map(|(_, name)| name);
        names.filter(|name| !name.is_empty() && *name != LAW)
    }
}

/// What `answer` makes of `file`, whose declarations are `given`.
pub fn answered(file: u32, given: &str, answer: &str) -> Answered {
    let sheets = unbound(answer);
    let refusal = sheets.first().and_then(|refusal| refusal.split_once(':'));
    let refusal = refusal.map(|(rank, message)| Fault {
        at: Origin {
            file,
            rank: rank.parse().unwrap_or_default(),
            ..Origin::default()
        },
        ..Fault::of_all(message)
    });
    let (lines, items) = match sheets[..] {
        [_, lines, items, laws] => (lines, items[..items.len() - 1].to_string() + laws),
        // The solver stopped.
        _ => ("", given.to_string()),
    };
    Answered {
        items,
        lines: lines.to_string(),
        refusal,
    }
}
