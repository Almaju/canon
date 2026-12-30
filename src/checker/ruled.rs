//! What is wrong in a loaded program, asked of `canonc`, which says where in
//! the sources too (`canonc/src/score/verdict.can`).

use crate::error::CanonError;
use crate::reading::{sheets, stretch, unbound};
use crate::stamped::Stamped;
use crate::wit::Wit;

/// What `canonc` says is wrong in the program `stamped`, whose bindings are of
/// the interfaces of `wit`; one with no entry is no error in a `library`.
/// `refusal` is what no body follows from.
pub fn judged(wit: &Wit, stamped: &Stamped, library: bool, refusal: &str) -> Vec<CanonError> {
    let lexicon: Vec<&str> = crate::loader::prelude_names().collect();
    let parts = [
        if library { "library" } else { "" },
        &lexicon.join("\n"),
        crate::reading::CANON_PACKAGES,
    ];
    let [files, sources] = stamped.traces.clone();
    let slots = vec![
        stamped.answer.clone(),
        stamped.program.clone(),
        refusal.to_string(),
        sheets(parts) + &sheets(bound(wit, &stamped.roster)),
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

/// The WIT of what the bindings of `roster` import.
pub(crate) fn bound<'a>(wit: &'a Wit, roster: &str) -> Vec<&'a str> {
    wit.naming(unbound(roster).first().copied().unwrap_or_default())
}
