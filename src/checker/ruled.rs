//! What is wrong in a loaded program, asked of `canonc`, which says where in
//! the sources too (`canonc/src/score/verdict.can`).

use crate::error::CanonError;
use crate::reading::{sheets, stretch, unbound};
use crate::stamped::Stamped;
use std::collections::BTreeSet;
use wit_parser::Resolve;

/// What `canonc` says is wrong in the program `stamped`, whose bindings are of
/// the interfaces of `wit`; one with no entry is no error in a `library`.
/// `refusal` is what no body follows from.
pub fn judged(wit: &Resolve, stamped: &Stamped, library: bool, refusal: &str) -> Vec<CanonError> {
    let lexicon: Vec<&str> = crate::loader::prelude_names().collect();
    let parts = [
        if library { "library" } else { "" },
        &lexicon.join("\n"),
        crate::add::CANON_PACKAGES,
    ];
    let interfaces = interfaces(wit, &stamped.roster);
    let [files, sources] = stamped.traces.clone();
    let slots = vec![
        stamped.answer.clone(),
        stamped.program.clone(),
        refusal.to_string(),
        sheets(parts) + &sheets(interfaces.as_deref()),
        files,
        sources,
    ];
    // A fault a line: the block of its file, a place there and a message.
    let report = crate::score::played("verdict", slots);
    let fault = |line: &str| {
        let mut parts = line.splitn(3, ' ');
        let block = parts.next()?.parse::<usize>().ok()?;
        let file = stamped.files.get(block.wrapping_sub(1));
        let (file, text) = file.map_or((0, ""), |(file, text)| (*file, text));
        let span = stretch(text, parts.next()?, 0).with_file(file);
        let message = parts.next()?.to_string();
        Some(CanonError::CheckError { message, span })
    };
    report.lines().filter_map(fault).collect()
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
