//! The sources as `canonc` lays them out (`canonc/src/horizon/leaflets.can`)
//! and as it sums up what they declare (`canonc/src/horizon/epitomes.can`),
//! one file on its own.

use crate::codegen::canonc::{at_once, kept, said};
use crate::error::{CanonError, Result};
use crate::reading::{sheets, stretch, unbound};

/// A source laid out.
pub struct Laid {
    /// Its canonical form, or why it does not read.
    pub text: Result<String>,
    /// Where it first differs from that form, or which import lines it lacks
    /// or has too many of.
    pub fault: Option<CanonError>,
}

/// `source` in canonical form.
pub fn format(source: &str) -> Result<String> {
    laid(&[(source, "", None, 0)]).remove(0).text
}

/// Each of these files laid out: its source, that source as `canonc` shortens
/// it (`""` when it does not), the import lines it needs (`Name from path`) where they are not the
/// ones it has, and its id.
pub fn laid(sources: &[(&str, &str, Option<&str>, u32)]) -> Vec<Laid> {
    let asked = sources.iter();
    let asked =
        asked.map(|(source, shorter, needs, _)| sheets([source, shorter, needs.unwrap_or("*")]));
    let said = answers(&asked.collect::<Vec<_>>(), |asked| said("layout", asked));
    let each = sources.iter().zip(said);
    let each = each.map(|((source, _, _, file), said)| {
        let said = said.unwrap_or_default();
        let [laid, fault] = unbound(&said)[..] else {
            let text = Err(unread(source, "", 0, *file));
            return Laid { text, fault: None };
        };
        let fault = fault.split_once(' ');
        Laid {
            text: match laid.strip_prefix('=') {
                Some(laid) => Ok(laid.to_string()),
                None => Err(unread(source, laid, 0, *file)),
            },
            fault: fault.map(|(place, message)| CanonError::FormatError {
                message: message.to_string(),
                span: stretch(source, place, 0).with_file(*file),
            }),
        }
    });
    each.collect()
}

/// How much of a source `canonc` is handed at once: its memory grows with it.
const BATCH: usize = 256 * 1024;

/// What `ask` answers each of `asked`, several at a time: nothing when it stops.
fn answers(asked: &[String], ask: impl Fn(String) -> Option<String> + Sync) -> Vec<Option<String>> {
    let mut batches: Vec<(usize, String)> = Vec::new();
    for one in asked {
        match batches.last_mut() {
            Some((count, batch)) if batch.len() + one.len() < BATCH => {
                *count += 1;
                *batch += one;
            }
            _ => batches.push((1, one.clone())),
        }
    }
    let answer = |(count, batch): &(usize, String)| {
        let said = ask(batch.clone()).unwrap_or_default();
        let said = unbound(&said).into_iter();
        let mut said: Vec<_> = said.map(|said| Some(said.to_string())).collect();
        said.resize(*count, None);
        said
    };
    let runs: Vec<_> = batches.chunks(batches.len().div_ceil(4).max(1)).collect();
    let said = at_once(&runs, |some| {
        some.iter().flat_map(answer).collect::<Vec<_>>()
    });
    said.into_iter().flatten().collect()
}

/// What `canonc` says of a text it does not read, `fault`, as an error of
/// the file whose `source` has that text at `from`.
fn unread(source: &str, fault: &str, from: usize, file: u32) -> CanonError {
    let (place, message) = fault.split_once(' ').unwrap_or_default();
    let message = match message {
        "" => "the reader stopped on this file".to_string(),
        message => message.to_string(),
    };
    let span = stretch(source, place, from).with_file(file);
    CanonError::ParseError { message, span }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Example,
    Passage,
    Type,
}

/// One of the things a file declares.
#[derive(Clone, Debug)]
pub struct Declaration {
    pub kind: Kind,
    /// All of it, in canonical form.
    pub text: String,
    /// What a passage is asked for: `Slept`, for `Future(Slept)` too.
    pub answer: String,
    /// The names a passage answers with, its refusals too, or the cases of a
    /// type.
    pub gives: Vec<String>,
    /// What a passage takes, or the parts of a type.
    pub takes: Vec<String>,
}

impl Declaration {
    /// The name of a type.
    pub fn defines(&self) -> Option<&str> {
        let name = self.text.split(|c: char| !c.is_alphanumeric()).next();
        name.filter(|_| self.kind == Kind::Type)
    }
}

/// What each of `sources` declares, and the faults of those of its
/// declarations that do not read: one costs nothing to the others.
pub fn declarations(sources: &[(&str, u32)]) -> Vec<(Vec<Declaration>, Vec<CanonError>)> {
    let asked: Vec<String> = sources.iter().map(|(text, _)| sheets([*text])).collect();
    let said = answers(&asked, |asked| kept("epitomes", asked));
    let each = sources.iter().zip(said).map(|((source, file), said)| {
        let mut found = Vec::new();
        let mut faults = Vec::new();
        let said = said.unwrap_or_else(|| {
            faults.push(unread(source, "", 0, *file));
            String::new()
        });
        for [at, epitome] in unbound(&said).as_chunks::<2>().0 {
            let at = at.parse().unwrap_or(0);
            // Imports declare nothing.
            let epitome = unbound(epitome);
            let [kind, text, rest @ ..] = &epitome[..] else {
                continue;
            };
            let kind = match *kind {
                "example" => Kind::Example,
                "passage" => Kind::Passage,
                "type" => Kind::Type,
                _ => {
                    faults.push(unread(source, text, at, *file));
                    continue;
                }
            };
            let names = |nth: usize| {
                let names = rest.get(nth).copied().unwrap_or_default();
                let names = names.split_whitespace().filter(|name| name.len() > 1);
                names.map(str::to_string).collect()
            };
            let mut gives: Vec<String> = names(1);
            let mut answer = String::new();
            if kind == Kind::Passage {
                gives.retain(|name| name != "Nothing");
                let named = rest.get(1).and_then(|names| names.split(' ').next());
                answer += named.unwrap_or_default();
            }
            found.push(Declaration {
                kind,
                answer,
                text: text.to_string(),
                gives,
                takes: names(2),
            });
        }
        (found, faults)
    });
    each.collect()
}
