//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::ast::{Expr, Item, Module, Origin, EQUATION};
use crate::packed::{packed_items, unpacked};
use crate::reading::{unbound, Fault};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

fn names_of(item: &Item) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    crate::ast::each_name(&mut item.clone(), &mut |name| {
        out.insert(name.clone());
    });
    out
}

/// The file `module` when some of its passages wait for a body, then each
/// file that says what a type it leads to is, behind the names of those
/// types: `near` is the file that declares a type.
pub fn question(module: &Module, near: &dyn Fn(&str) -> Option<Rc<Module>>) -> Option<String> {
    let waits = |item: &Item| matches!(item, Item::Function(f) if f.body.is_empty() && f.extern_wasm.is_none());
    if !module.items.iter().any(waits) {
        return None;
    }
    let mut asked: Vec<String> = module.items.iter().flat_map(names_of).collect();
    let mut seen: BTreeSet<String> = declared(module);
    let mut files: Vec<(Vec<String>, Rc<Module>)> = Vec::new();
    while let Some(name) = asked.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(file) = near(&name) else { continue };
        asked.extend(told(&file, &name));
        match files.iter_mut().find(|(_, other)| Rc::ptr_eq(other, &file)) {
            Some((names, _)) => names.push(name),
            None => files.push((vec![name], file)),
        }
    }
    let mut sheets = vec![packed_items(&module.items)?];
    for (names, file) in files {
        sheets.extend([names.join(" "), packed_items(&file.items)?]);
    }
    let sheets = sheets.iter().map(|s| format!("{}:{s}", s.len()));
    Some(sheets.collect())
}

/// Each file of `files` by the types without parameters that it declares.
pub fn by_type(files: impl IntoIterator<Item = Rc<Module>>) -> HashMap<String, Rc<Module>> {
    let mut out = HashMap::new();
    for file in files {
        for item in &file.items {
            if let Item::TypeDef(def) = item {
                if def.generic_params.is_empty() {
                    out.insert(def.name.clone(), file.clone());
                }
            }
        }
    }
    out
}

/// The names that what `file` says of its type `name` leads to: those of its
/// definition, and of the texts it is read from.
fn told(file: &Module, name: &str) -> BTreeSet<String> {
    let own = declared(file);
    let mut out = BTreeSet::new();
    let mut asked = vec![name.to_string()];
    while let Some(name) = asked.pop() {
        let of_it = file.items.iter().filter(|item| match item {
            Item::TypeDef(def) => def.name == name,
            Item::Function(f) => f.sides().is_some_and(|(l, _)| shape(l, &name).is_some()),
        });
        for found in of_it.flat_map(names_of) {
            if out.insert(found.clone()) && own.contains(&found) {
                asked.push(found);
            }
        }
    }
    out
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

// `text -> Op`, where the text is a literal or has holes.
fn shape<'a>(l: &'a Expr, op: &str) -> Option<&'a Expr> {
    let text = |t: &&Expr| matches!(t, Expr::FormatLit { .. } | Expr::StringLit { .. });
    argument(l, op).filter(text)
}

// What a constructor of one input is given.
fn argument<'a>(e: &'a Expr, op: &str) -> Option<&'a Expr> {
    match e {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method == op && args.is_empty() => Some(receiver),
        Expr::Constructor { name, args, .. } if name == op && args.len() == 1 => Some(&args[0]),
        _ => None,
    }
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
