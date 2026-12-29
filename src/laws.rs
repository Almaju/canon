//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::ast::{Item, Module, Origin, EQUATION};
use crate::packed::unpacked;
use crate::reading::{sheets, unbound, Fault};
use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeSet;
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

/// What `answer` makes of the file `module`.
pub struct Answered {
    /// What it declares, with the bodies that were found, or as written.
    pub module: Module,
    /// Its laws over the types each names, which the checker reads like any
    /// other declaration.
    pub laws: Vec<Item>,
    /// Why no body follows from the laws.
    pub refusal: Option<Fault>,
}

pub fn answered(module: &Module, answer: &str) -> Answered {
    let item = |rank: &str| {
        module
            .items
            .get(rank.parse::<usize>().ok()?.checked_sub(1)?)
    };
    let answer = unbound(answer);
    let sheet = |n: usize| answer.get(n).copied().unwrap_or_default();
    let refusal = sheet(0).split_once(':');
    let refusal = refusal.map(|(rank, message)| Fault {
        at: item(rank).map_or(Origin::default(), Item::at),
        ..Fault::of_all(message)
    });
    let from: Vec<&Item> = sheet(2).split_whitespace().filter_map(item).collect();
    let mut laws = unpacked(sheet(3)).items;
    for (law, from) in laws.iter_mut().zip(&from) {
        law.come_from(from.at());
        if let Item::Function(law) = law {
            law.name = EQUATION.to_string();
        }
    }
    let items = match refusal {
        Some(_) => {
            let is_law = |item: &&Item| from.iter().any(|from| from.at() == item.at());
            let items = module.items.iter().filter(|item| !is_law(item));
            items.cloned().collect()
        }
        None => {
            let mut items = unpacked(sheet(1)).items;
            placed(&mut items, &module.items);
            items
        }
    };
    let module = Module {
        items,
        ..module.clone()
    };
    Answered {
        module,
        laws,
        refusal,
    }
}

fn declared(module: &Module) -> BTreeSet<String> {
    let names = module.items.iter().filter_map(|item| match item {
        Item::TypeDef(def) => Some(def.name.clone()),
        Item::Function(_) => None,
    });
    names.collect()
}

/// The types of a file that were found from its laws.
pub fn names_found(given: &Module, found: &Module) -> Vec<String> {
    let given = declared(given);
    declared(found).difference(&given).cloned().collect()
}

/// Says of each of `found`, the bodies that the laws of `given` ask for,
/// which declaration it comes from: the one of its header, or that of the
/// item before it.
fn placed(found: &mut [Item], given: &[Item]) {
    let mut given: Vec<(Item, &Item)> = given.iter().map(|item| (header(item), item)).collect();
    let mut last = given[0].1.at();
    for item in found {
        let this = header(item);
        if let Some(at) = given.iter().position(|(header, _)| *header == this) {
            let from = given.remove(at).1;
            last = from.at();
            if let (Item::TypeDef(item), Item::TypeDef(from)) = (&mut *item, from) {
                item.function = from.function;
            }
        }
        item.come_from(last);
    }
}

/// What an item is: a function by its header.
fn header(item: &Item) -> Item {
    let mut item = item.clone();
    item.come_from(Origin::default());
    match &mut item {
        Item::Function(f) if f.sides().is_none() => f.body.clear(),
        Item::Function(_) => {}
        Item::TypeDef(t) => t.function = false,
    }
    item
}
