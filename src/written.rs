//! The sources as `canonc` lays them out (`canonc/src/horizon/leaflets.can`)
//! and as it sums up what they declare (`canonc/src/horizon/epitomes.can`),
//! one file on its own.

use crate::codegen::canonc::{kept, said};
use crate::error::{CanonError, Result, Span};
use crate::loader::imports_of;
use crate::reading::{sheets, stretch, unbound};
use std::collections::BTreeMap;

/// `source` in canonical form.
pub fn format(source: &str) -> Result<String> {
    let imports = imports_of(source).into_iter();
    let imports: Vec<String> = imports
        .map(|(n, path)| format!("{n} from {path}"))
        .collect();
    laid(&[(source, &imports)]).remove(0)
}

/// Each of `sources` in canonical form, its import lines replaced by those
/// beside it (`Name from path`), which the loader found the file needs.
pub fn laid(sources: &[(&str, &[String])]) -> Vec<Result<String>> {
    let asked = sources.iter().map(|(source, imports)| {
        let mut by_path: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, path) in imports.iter().filter_map(|line| line.split_once(" from ")) {
            by_path.entry(path).or_default().push(name);
        }
        let lines = by_path.into_iter();
        let lines = lines.map(|(path, names)| format!("{} from {path}\n", names.join(" & ")));
        sheets([source, &lines.collect::<String>()[..]])
    });
    let said = answers(&asked.collect::<Vec<_>>(), |asked| said("layout", asked));
    let each = sources.iter().zip(said);
    let each = each.map(|((source, _), laid)| {
        let laid = laid.unwrap_or_default();
        match laid.strip_prefix('=') {
            Some(laid) => Ok(laid.to_string()),
            None => Err(unread(source, &laid, 0, 0)),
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
    let runs = batches.chunks(batches.len().div_ceil(4).max(1));
    std::thread::scope(|scope| {
        let runs = runs.map(|some| scope.spawn(|| some.iter().flat_map(&answer).collect()));
        let runs: Vec<std::thread::ScopedJoinHandle<Vec<Option<String>>>> = runs.collect();
        let said = runs.into_iter().flat_map(|run| run.join().unwrap());
        said.collect()
    })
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
    /// Of a passage, its first line.
    pub header: String,
    /// What a passage is asked for: `Slept`, for `Future(Slept)` too.
    pub answer: String,
    /// The names a passage answers with, its refusals too, or the cases of a
    /// type.
    pub gives: Vec<String>,
    /// What a passage takes, or the parts of a type.
    pub takes: Vec<String>,
    /// Where it starts in the file.
    pub at: usize,
}

impl Declaration {
    /// The name of a type.
    pub fn defines(&self) -> Option<&str> {
        let name = self.text.split(|c: char| !c.is_alphanumeric()).next();
        name.filter(|_| self.kind == Kind::Type)
    }

    /// Where it names `name` in `source`, the text of its file.
    pub fn place(&self, name: &str, source: &str) -> Span {
        let text = source.get(self.at..).unwrap_or_default();
        // A passage names what it takes first.
        let from = match self.kind {
            Kind::Passage => text.find("->").unwrap_or(0),
            _ => 0,
        };
        let is_word = |at: usize| {
            let apart = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            apart(text[..at].chars().next_back()) && apart(text[at + name.len()..].chars().next())
        };
        let mut found = text.match_indices(name).map(|(at, _)| at);
        let at = found.find(|at| *at >= from && is_word(*at)).unwrap_or(0);
        stretch(
            source,
            &format!("{}:{}", at + 1, at + name.len() + 1),
            self.at,
        )
    }
}

/// What each of `sources` declares, and the faults of those of its
/// declarations that do not read: one costs nothing to the others.
pub fn declarations(sources: &[(&str, u32)]) -> Vec<(Vec<Declaration>, Vec<CanonError>)> {
    let blocks: Vec<Vec<(usize, &str)>> = sources.iter().map(|(text, _)| blocks(text)).collect();
    let asked = blocks.iter().flatten().map(|(_, block)| sheets([*block]));
    let asked: Vec<String> = asked.collect();
    let mut said = answers(&asked, |asked| kept("epitomes", asked)).into_iter();
    let each = sources.iter().zip(blocks).map(|((source, file), blocks)| {
        let mut found = Vec::new();
        let mut faults = Vec::new();
        for (at, _) in blocks {
            let Some(epitome) = said.next().flatten() else {
                faults.push(unread(source, "", at, *file));
                continue;
            };
            // Imports declare nothing.
            let epitome = unbound(&epitome);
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
                header: rest.first().copied().unwrap_or_default().to_string(),
                gives,
                takes: names(2),
                at,
            });
        }
        (found, faults)
    });
    each.collect()
}

/// The declarations of `text`, and its imports, with where they start: each
/// at the margin.
fn blocks(text: &str) -> Vec<(usize, &str)> {
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let is_first = starts.is_empty() && !line.trim().is_empty();
        let is_start = !line.starts_with(|c: char| c.is_whitespace() || ")]}".contains(c));
        if is_first || is_start {
            starts.push(at);
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    let each = starts
        .iter()
        .zip(ends)
        .map(|(start, end)| (*start, &text[*start..end]));
    each.collect()
}

/// Formatting is a compiler phase: a divergence from canonical form is
/// a `FormatError`, the same standing as a lex, parse, or check error.
/// The canonical form is *defined* by the layout, so the
/// phase is `canonc`'s layout beside the written source: there is no
/// second rulebook to drift from it. Returns the error pointing at the
/// first place `source` diverges from its `canonical` form, or `None`
/// when it is already canonical. `file` is the offending file's id (`error::file_id`).
pub fn format_error(source: &str, canonical: &str, file: u32) -> Option<CanonError> {
    if canonical == source {
        return None;
    }
    Some(CanonError::FormatError {
        message: format!(
            "not canonically formatted: run `canon check --fix`, which writes\n{}",
            divergence_diff(source, canonical)
        ),
        span: divergence_span(source, canonical).with_file(file),
    })
}

/// Lines shown on each side of a format diff before it is cut.
const DIFF_LINES: usize = 8;

/// The lines `source` and its `canonical` form differ on, between the
/// lines they share at both ends: what is written (`-`), then what
/// `--fix` writes (`+`).
fn divergence_diff(source: &str, canonical: &str) -> String {
    let written: Vec<&str> = source.lines().collect();
    let wanted: Vec<&str> = canonical.lines().collect();
    let head = written
        .iter()
        .zip(&wanted)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = written[head..]
        .iter()
        .rev()
        .zip(wanted[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let side = |lines: &[&str], mark: char| {
        let mut out: Vec<String> = lines
            .iter()
            .take(DIFF_LINES)
            .map(|l| format!("  {mark} {l}"))
            .collect();
        if lines.len() > DIFF_LINES {
            out.push(format!("  {mark} …"));
        }
        out
    };
    let mut out = side(&written[head..written.len() - tail], '-');
    out.extend(side(&wanted[head..wanted.len() - tail], '+'));
    out.join("\n")
}

/// Span of the first divergence between `source` and its `canonical`
/// form: the first differing line, from the first differing character
/// to the end of that line. When one text is a prefix of the other the
/// span sits at `source`'s end (canonical has more lines) or on the
/// first surplus source line.
fn divergence_span(source: &str, canonical: &str) -> Span {
    let mut offset = 0usize;
    let mut line_no = 1u32;
    let mut src_lines = source.split_inclusive('\n');
    let mut canon_lines = canonical.split_inclusive('\n');
    loop {
        match (src_lines.next(), canon_lines.next()) {
            (Some(s), Some(c)) if s == c => {
                offset += s.len();
                line_no += 1;
            }
            (Some(s), Some(c)) => {
                let mut column = 1u32;
                let mut byte = 0usize;
                for ((i, sc), cc) in s.char_indices().zip(c.chars()) {
                    if sc != cc {
                        byte = i;
                        break;
                    }
                    column += 1;
                    byte = i + sc.len_utf8();
                }
                let line_end = offset + s.strip_suffix('\n').unwrap_or(s).len();
                return Span::new(offset + byte, line_end.max(offset + byte), line_no, column);
            }
            (Some(s), None) => {
                let line_end = offset + s.strip_suffix('\n').unwrap_or(s).len();
                return Span::new(offset, line_end, line_no, 1);
            }
            (None, _) => return Span::new(offset, offset, line_no, 1),
        }
    }
}
