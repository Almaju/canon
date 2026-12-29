//! What is wrong in a loaded program, asked of `canonc`: its `Ruling`
//! (`canonc/src/checked/ruling.can`) reads its roster, and answers
//! with the number of the declaration and, behind each dot, the number of
//! the piece in the one it is in: `4.2` is the second input of the fourth
//! declaration, and `4.0` its answer.

use crate::ast::*;
use crate::reading::{sheets, statement, unbound, Fault};
use std::collections::BTreeSet;
use wit_parser::Resolve;

/// What `canonc` says is wrong in the program `roster` holds, which the items
/// of `module` make; one with no entry is no error in a `library`.
pub fn ruled(module: &Module, roster: &str, library: bool) -> Vec<Fault> {
    let lexicon: Vec<&str> = crate::loader::prelude_names().collect();
    let parts = [
        if library { "library" } else { "" },
        &lexicon.join("\n"),
        include_str!("../canon_packages.txt"),
    ];
    let interfaces = interfaces(super::wit(module), roster);
    let question = roster.to_string() + &sheets(parts) + &sheets(interfaces.as_deref());
    match crate::codegen::canonc::said("ruling", question) {
        Some(ruling) => placed(module, &ruling),
        None => vec![Fault::of_all("the checker stopped on this program")],
    }
}

/// The faults that `canonc` writes, each behind its place in `module`.
pub(crate) fn placed(module: &Module, faults: &str) -> Vec<Fault> {
    let faults = faults.lines().filter_map(|line| line.split_once(' '));
    let fault = |(place, message): (&str, &str)| {
        let (nth, path) = place.split_once('.').unwrap_or((place, ""));
        let nth = nth.parse().unwrap_or(0_usize);
        let item = module.items.get(nth.wrapping_sub(1));
        let handed = item.cloned().map(written);
        Fault {
            at: item.map(Item::at).unwrap_or_default(),
            is_law: matches!(item, Some(Item::Function(f)) if f.is_law()),
            message: message.to_string(),
            item: handed.and_then(|item| statement(&item)).unwrap_or_default(),
            path: path.to_string(),
        }
    };
    faults.map(fault).collect()
}

/// The WIT of what the bindings of `roster` import, and of the types it names.
pub(crate) fn interfaces(resolve: &Resolve, roster: &str) -> Option<String> {
    let lines = *unbound(roster).first()?;
    let of = |(id, _): &(wit_parser::InterfaceId, &wit_parser::Interface)| {
        let home = resolve.id_of(*id);
        home.is_some_and(|home| lines.contains(&format!(" {home}#")))
    };
    let mut wanted: Vec<_> = resolve
        .interfaces
        .iter()
        .filter(of)
        .map(|(id, _)| id)
        .collect();
    let mut seen = BTreeSet::new();
    let mut packages = Vec::new();
    while let Some(id) = wanted.pop() {
        if seen.insert(id) {
            wanted.extend(resolve.interface_direct_deps(id));
            packages.extend(resolve.interfaces[id].package);
        }
    }
    packages.sort();
    packages.dedup();
    let (first, others) = packages.split_first()?;
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    printer.print(resolve, *first, others).ok()?;
    Some(printer.output.into())
}

/// `item` for the packer: a law and an example are passages from their inputs
/// to what they say.
pub(crate) fn written(mut item: Item) -> Item {
    if let Item::Function(f) = &mut item {
        if f.sides().is_some() {
            f.name = "Bool".to_string();
        }
    }
    item
}
