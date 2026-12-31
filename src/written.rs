//! The sources as `canonc` lays them out (`canonc/src/sources/laid-files.can`)
//! and as it sums up what they declare (`canonc/src/sources/summaries.can`),
//! one file on its own.

use crate::codegen::canonc::{kept, said};
use crate::host::Fault;
use crate::reading::{sheets, unbound};

/// `source` in canonical form, or why it does not read.
pub fn format(source: &str) -> Result<String, Fault> {
    let said = said("layout", sheets([source, "", "*"])).unwrap_or_default();
    let [laid, plea, _] = unbound(unbound(&said).first().unwrap_or(&""))[..] else {
        let message = "the reader stopped on this file".to_string();
        return Err(Fault {
            message,
            ..Fault::default()
        });
    };
    match plea {
        "" => Ok(laid.to_string()),
        plea => Err(placed(source, &[plea.to_string()]).remove(0)),
    }
}

/// Where `source` has each of `pleas`, the first character of its place and
/// the one after its last, then a message.
fn placed(source: &str, pleas: &[String]) -> Vec<Fault> {
    let group = ["", source].into_iter();
    let group = sheets(group.chain(pleas.iter().map(String::as_str)));
    let rows = said("spotted", sheets(["", &group])).unwrap_or_default();
    unbound(&rows).into_iter().map(Fault::of).collect()
}

/// Where `source` first differs from its canonical form, if it reads.
pub fn strayed(source: &str) -> Option<Fault> {
    let said = said("layout", sheets([source, "", "*"])).unwrap_or_default();
    let [_, _, fault] = unbound(unbound(&said).first()?)[..] else {
        return None;
    };
    placed(source, &[fault.to_string()])
        .pop()
        .filter(|_| !fault.is_empty())
}

/// What stops each declaration of `source` that does not read: one costs
/// nothing to the others.
pub fn unread(source: &str) -> Vec<Fault> {
    let said = kept("epitomes", sheets([source])).unwrap_or_default();
    let epitomes = unbound(unbound(&said).first().unwrap_or(&""));
    let pleas = epitomes
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|[at, epitome]| {
            let [kind, plea, ..] = unbound(epitome)[..] else {
                return None;
            };
            let (place, message) = plea.split_once(' ')?;
            let (from, to) = place.split_once(':').filter(|_| kind == "!")?;
            let [at, from, to] = [at, from, to].map(|n| n.parse::<usize>().unwrap_or(0));
            Some(format!("{}:{} {message}", at + from, at + to))
        });
    placed(source, &pleas.collect::<Vec<_>>())
}
