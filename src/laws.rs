//! Passages that their laws define: which ones wait for a body, the question
//! put to `canonc` for them (`canonc/src/solved/appeal.can`) and what its
//! answer makes of the file. A free type name in a law stands for any value.
use crate::ast::{Expr, Item, Module};
use crate::error::CanonError;
use crate::packed::{packed_items, unpacked};
use crate::reading::unbound;
use crate::spans::{placed, stated};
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
    let waits = |item: &Item| matches!(item, Item::Function(f) if f.body.exprs.is_empty() && f.extern_wasm.is_none());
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
                    out.insert(def.name.name.clone(), file.clone());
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
            Item::TypeDef(def) => def.name.name == name,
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
    pub refusal: Option<CanonError>,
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
    let refusal = refusal.map(|(rank, message)| CanonError::CheckError {
        message: message.to_string(),
        span: item(rank).map_or(module.span, Item::span),
    });
    let from: Vec<&Item> = sheet(2).split_whitespace().filter_map(item).collect();
    let mut laws = unpacked(sheet(3)).items;
    for (law, from) in laws.iter_mut().zip(&from) {
        stated(law, from);
    }
    let items = match refusal {
        Some(_) => {
            let is_law = |item: &&Item| from.iter().any(|from| from.span() == item.span());
            let items = module.items.iter().filter(|item| !is_law(item));
            items.cloned().collect()
        }
        None => {
            let functions = module.items.iter().filter_map(|item| match item {
                Item::TypeDef(def) if def.function => Some(&def.name.name),
                _ => None,
            });
            let functions = functions.collect::<BTreeSet<_>>();
            let mut items = unpacked(sheet(1)).items;
            placed(&mut items, &module.items);
            for item in &mut items {
                if let Item::TypeDef(def) = item {
                    def.function |= functions.contains(&def.name.name);
                }
            }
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
        Item::TypeDef(def) => Some(def.name.name.clone()),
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
        } if method.name == op && args.is_empty() => Some(receiver),
        Expr::Constructor { name, args, .. } if name.name == op && args.len() == 1 => {
            Some(&args[0])
        }
        _ => None,
    }
}
