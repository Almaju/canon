//! What is wrong in a loaded program, asked of `canonc`: its `Ruling`
//! (`canonc/src/checked/ruling.can`) reads its roster, and answers
//! with the number of the declaration and, behind each dot, the number of
//! the piece in the one it is in: `4.2` is the second input of the fourth
//! declaration, and `4.0` its answer.

use crate::reading::{sheets, unbound, Fault};
use crate::stamped::Stamped;
use std::collections::BTreeSet;
use wit_parser::Resolve;

/// What `canonc` says is wrong in the program `stamped`, whose bindings are of
/// the interfaces of `wit`; one with no entry is no error in a `library`.
pub fn ruled(wit: &Resolve, stamped: &Stamped, library: bool) -> Vec<Fault> {
    let lexicon: Vec<&str> = crate::loader::prelude_names().collect();
    let parts = [
        if library { "library" } else { "" },
        &lexicon.join("\n"),
        include_str!("../canon_packages.txt"),
    ];
    let interfaces = interfaces(wit, &stamped.roster);
    let question = stamped.roster.clone() + &sheets(parts) + &sheets(interfaces.as_deref());
    match crate::codegen::canonc::said("ruling", question) {
        Some(ruling) => stamped.placed(&ruling),
        None => vec![Fault::of_all("the checker stopped on this program")],
    }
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
