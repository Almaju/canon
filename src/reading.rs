//! The files a program is made of, handed to `canonc`: it says which ones to
//! read, what each declares and what the program loads
//! (`canonc/src/score/load-movement.can`).

use crate::add::CANON_PACKAGES;
use crate::error::{CanonError, Span};
use crate::loader::{urn_base_for_bundled_path, BundledFile, PRELUDE};
use crate::prelude;
use crate::score::played;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A file by its package (`""` for the one being read), its path in it, its
/// id, its text, where it is and the interface it binds.
#[derive(Clone)]
pub struct Filed {
    pub origin: String,
    pub place: String,
    pub file: u32,
    pub text: Arc<str>,
    pub path: PathBuf,
    pub urn: Option<String>,
}

impl Filed {
    /// How `canonc` calls it.
    pub fn berth(&self) -> String {
        format!("{}:{}", self.origin, self.place)
    }
}

/// The files that those of the package `owner` see, the prelude's aside.
pub struct Shelf {
    pub owner: String,
    pub files: Vec<Filed>,
}

/// `texts` as `canonc` reads them side by side.
pub fn sheets<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let sheet = |text: &str| format!("{}:{text}", text.len());
    texts.into_iter().map(sheet).collect()
}

/// The texts of `sheets`.
pub fn unbound(sheets: &str) -> Vec<&str> {
    texts(sheets).collect()
}

/// The texts of `sheets`, one after the other.
pub fn texts(mut sheets: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (len, rest) = sheets.split_once(':')?;
        let (sheet, rest) = rest.split_at_checked(len.parse().ok()?)?;
        sheets = rest;
        Some(sheet)
    })
}

/// What an answer to `text` is kept under.
pub fn key(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// What was said of each file of the last package read, by its rank, and the
/// files it was read among: the tests of a package are programs over the same.
static READ: Mutex<Option<(String, BTreeMap<usize, String>)>> = Mutex::new(None);

impl Shelf {
    /// The files of the prelude but those that `files` stand for.
    pub fn bundled(&self) -> Vec<&'static BundledFile> {
        let own: HashSet<&str> = { self.files.iter() }
            .filter(|file| file.origin == PRELUDE)
            .map(|file| &file.place[..])
            .collect();
        let files = prelude::files().iter();
        files.filter(|file| !own.contains(file.path)).collect()
    }

    /// What `canonc` makes of the program entered at `entries`, with what
    /// declares the types `families`, as `mode` asks it: `program`, `part` for
    /// a part of one, `read` for what the files declare alone, `solved` for
    /// what their laws give too.
    pub fn asked(
        &self,
        entries: &[String],
        mode: &str,
        families: &str,
    ) -> Result<Vec<String>, CanonError> {
        let bundled = self.bundled();
        let mut sources = String::new();
        let mut rows = String::new();
        for (file, links) in self.files.iter().zip(self.links()) {
            sources += &sheets([&file.origin[..], &file.place, &file.text]);
            let names: Vec<&str> = declared(&file.text).collect();
            let row = [
                &file.berth()[..],
                &format!("{}:{}", file.origin, file.module()),
                &file.text.len().to_string(),
                &links,
                &names.join(" "),
                "",
                file.urn.as_deref().unwrap_or_default(),
            ];
            rows += &sheets([&sheets(row)[..]]);
        }
        let mut trees = String::new();
        for file in bundled {
            sources += &sheets([PRELUDE, file.path, file.written]);
            let told = prelude::told(file);
            trees += &sheets([&told.laws[..], told.tree()]);
            let berth = format!("{PRELUDE}:{}", file.path);
            let urn = urn_base_for_bundled_path(file.path).unwrap_or_default();
            rows += &sheets([&sheets([&berth[..], "", "", "", "", "c", &urn])[..]]);
        }
        let key = self.owner.clone() + &sources;
        let mut read = match READ.lock().unwrap().take() {
            Some((of, read)) if of == key => read,
            _ => BTreeMap::new(),
        };
        let ranks = |ranks: Vec<usize>| {
            let ranks: Vec<String> = ranks.iter().map(usize::to_string).collect();
            ranks.join(" ")
        };
        let of = |entry: &String| self.files.iter().position(|file| file.berth() == *entry);
        let started = entries.iter().filter_map(of).map(|nth| nth + 1);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let settings = [
            mode,
            &ranks(started.collect()),
            families,
            &threads.to_string(),
            &ranks(read.keys().copied().collect()),
        ];
        let slots = vec![
            sources,
            self.owner.clone(),
            rows,
            trees,
            sheets(settings),
            CANON_PACKAGES.to_string(),
            sheets(read.values().map(String::as_str)),
        ];
        let answer = played("load", slots);
        let mut parts = unbound(&answer).into_iter();
        let pages = match parts.next() {
            Some("loaded") => parts.next_back().unwrap_or_default(),
            Some("read") => "",
            _ => return Err(self.fault(&parts.collect::<Vec<_>>())),
        };
        let pages = unbound(pages);
        let pages = pages.as_chunks::<2>().0.iter();
        read.extend(pages.filter_map(|[rank, page]| Some((rank.parse().ok()?, page.to_string()))));
        *READ.lock().unwrap() = Some((key, read));
        Ok(parts.map(str::to_string).collect())
    }

    /// The file at `rank`, from 1.
    pub fn at(&self, rank: usize) -> Option<&Filed> {
        self.files.get(rank.checked_sub(1)?)
    }

    /// What stops a load: a fault where a file has it, or a message, the words
    /// it is about and the files that may write them.
    fn fault(&self, parts: &[&str]) -> CanonError {
        let (message, span) = match parts {
            [plea] => {
                let mut parts = plea.splitn(3, ' ');
                let mut part = || parts.next().unwrap_or_default();
                let file = part().parse().ok().and_then(|rank| self.at(rank));
                let place = part();
                let span = file.map(|file| stretch(&file.text, place, 0).with_file(file.file));
                (part(), span)
            }
            [message, words, ranks] => {
                let ranks = ranks.split(' ').filter_map(|rank| rank.parse().ok());
                let mut files = ranks.filter_map(|rank| self.at(rank));
                let of = |file: &Filed| Some(written_at(&file.text, words)?.with_file(file.file));
                (*message, files.find_map(of))
            }
            _ => ("the loader stopped on this program", None),
        };
        CanonError::CheckError {
            message: message.to_string(),
            span: span.unwrap_or_default(),
        }
    }
}

/// What starts a line at the margin, a name declared among others.
fn declared(text: &str) -> impl Iterator<Item = &str> {
    let names = text.lines().filter_map(|line| line.split_once(" = "));
    names.map(|(name, _)| name)
}

/// The place that `at` gives in what `text` has at `from`, by its first
/// character and the one after its last.
pub fn stretch(text: &str, at: &str, from: usize) -> Span {
    let at = at.split_once(':').unwrap_or_default();
    let (Ok(start), Ok(end)) = (at.0.parse::<usize>(), at.1.parse::<usize>()) else {
        return Span::default();
    };
    let (start, end) = (from + start.saturating_sub(1), from + end.saturating_sub(1));
    let before = text.get(..start).unwrap_or_default();
    let line = before.matches('\n').count() as u32 + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count() as u32
        + 1;
    Span::new(start, end, line, column)
}

/// Where `words` are first written in `text`, whole.
fn written_at(text: &str, words: &str) -> Option<Span> {
    let words = words.trim();
    let is_word = |c: char| c.is_ascii_alphanumeric();
    let mut ats = text.match_indices(words).filter(|(at, _)| {
        !text[..*at].ends_with(is_word) && !text[at + words.len()..].starts_with(is_word)
    });
    let (at, _) = ats.next().filter(|_| !words.is_empty())?;
    let line = text[..at].matches('\n').count() as u32 + 1;
    let column = text[..at].chars().rev().take_while(|c| *c != '\n').count() as u32 + 1;
    Some(Span::new(at, at + words.len(), line, column))
}
