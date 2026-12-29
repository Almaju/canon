//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::ast::{Item, EQUATION};
use crate::packed::unpacked;
use crate::reading::{sheets, unbound, Fault};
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

/// What `answer` makes of the file whose declarations are `given`.
pub struct Answered {
    /// What it declares, with the bodies that were found, or as written, then
    /// its laws over the types each names, which the checker reads like any
    /// other declaration.
    pub items: Vec<Item>,
    /// The types that were found.
    pub names: Vec<String>,
    /// Why no body follows from the laws.
    pub refusal: Option<Fault>,
}

pub fn answered(given: &[Item], answer: &str) -> Answered {
    let at = |rank: &str| {
        let item = given.get(rank.parse::<usize>().ok()?.checked_sub(1)?);
        item.map(Item::at)
    };
    let at = |rank: &str| at(rank).unwrap_or_default();
    let sheets = unbound(answer);
    let sheet = |n: usize| sheets.get(n).copied().unwrap_or_default();
    let refusal = sheet(0).split_once(':').map(|(rank, message)| Fault {
        at: at(rank),
        ..Fault::of_all(message)
    });
    let mut items = match sheets.len() {
        // The solver stopped.
        1 => given.to_vec(),
        _ => unpacked(sheet(2)).items,
    };
    items.extend(unpacked(sheet(3)).items);
    let mut names = Vec::new();
    let lines = sheet(1).lines().filter_map(|line| line.split_once(' '));
    for (item, (rank, name)) in items.iter_mut().zip(lines) {
        item.come_from(at(rank));
        match (item, name) {
            (_, "") => {}
            (Item::Function(law), EQUATION) => law.name = name.to_string(),
            _ => names.push(name.to_string()),
        }
    }
    Answered {
        items,
        names,
        refusal,
    }
}
