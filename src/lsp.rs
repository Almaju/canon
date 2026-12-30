//! `canon lsp`: the language server, over stdin and stdout. What a message
//! asks for and what is answered are `canonc`'s to say
//! (`canonc/src/editor/`); here are the messages, the open files, and what
//! the compiler finds in them.

use crate::checker;
use crate::codegen::canonc::said;
use crate::error::CanonError;
use crate::loader::{file_id_of, in_sight, is_bundled, is_packaged, load_open, wit_of};
use crate::reading::{sheets, unbound};
use crate::written::{declarations, format, format_error, Kind};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, Write};
use std::path::Path;

pub fn run() {
    let mut reader = io::stdin().lock();
    // What each open file holds, by its URI.
    let mut open: HashMap<String, String> = HashMap::new();
    while let Some(message) = read(&mut reader) {
        let heard = asked(&["heard", env!("CARGO_PKG_VERSION"), &message]);
        let heard = unbound(&heard);
        let [errand, uri, path, text, reply] = heard[..] else {
            continue;
        };
        send(reply);
        match errand {
            "" => {}
            "close" => drop(open.remove(uri)),
            "exit" => return,
            "open" | "reread" => {
                let read = (errand == "reread").then(|| std::fs::read_to_string(path));
                let text = match read {
                    Some(Ok(text)) => text,
                    Some(Err(_)) => open.remove(uri).unwrap_or_default(),
                    None => text.to_string(),
                };
                send(&asked(&["diagnosed", uri, &faults(&text, Path::new(path))]));
                open.insert(uri.to_string(), text);
            }
            _ => {
                let source = open.get(uri).map_or("", |text| text);
                send(&answer(errand, &message, source, Path::new(path)));
            }
        }
    }
}

fn asked(question: &[&str]) -> String {
    said("editor", sheets(question.iter().copied())).unwrap_or_default()
}

/// The answer to `message`, about a place in the file at `path`, open as
/// `source`.
fn answer(errand: &str, message: &str, source: &str, path: &Path) -> String {
    if errand == "formatting" {
        let laid = format(source).unwrap_or_else(|_| source.to_string());
        return asked(&[errand, message, source, &laid, "", "", "", ""]);
    }
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut rows = String::new();
    for (file, item) in in_sight(path, source) {
        let kind = match item.kind {
            Kind::Example => "example",
            Kind::Passage => "passage",
            Kind::Type => "type",
        };
        let (gives, takes) = (item.gives.join(" "), item.takes.join(" "));
        let (place, start) = (file.to_string_lossy(), item.at.to_string());
        rows += &sheets([
            &place,
            kind,
            &item.text,
            &item.header,
            &item.answer,
            &gives,
            &takes,
            &start,
        ]);
        if errand == "definition" && !files.contains_key(&*place) {
            let text = match file == path {
                true => Ok(source.to_string()),
                false => std::fs::read_to_string(&file),
            };
            files.extend(text.map(|text| (place.to_string(), text)));
        }
    }
    let files = { files.iter() }.flat_map(|(path, text)| [&path[..], text]);
    // A binding is declared in the WIT it comes from.
    let wit = (errand == "definition").then(|| wit_of(path)).flatten();
    let (wit, declared) = wit.unwrap_or_default();
    let wit = wit.to_string_lossy();
    asked(&[
        errand,
        message,
        source,
        "",
        &wit,
        &declared,
        &sheets(files),
        &rows,
    ])
}

/// What is wrong in `source`, the text of the file at `path`, a line from 0,
/// two columns and a message each.
fn faults(source: &str, path: &Path) -> String {
    let each = check(source, path).into_iter().map(|error| {
        let span = error.span();
        let from = span.column.saturating_sub(1) as usize;
        let to = from + span.end.saturating_sub(span.start).max(1);
        let line = span.line.saturating_sub(1).to_string();
        sheets([
            &line[..],
            &from.to_string(),
            &to.to_string(),
            error.message(),
        ])
    });
    each.collect()
}

/// What `canon check` says of `source`, the text of the file at `path`:
/// every declaration that does not read, or else what the program gets
/// wrong. A file with no entry is checked as a library's.
fn check(source: &str, path: &Path) -> Vec<CanonError> {
    let path = path.canonicalize().unwrap_or(path.to_path_buf());
    // What is fetched or generated is not the reader's to repair.
    if is_packaged(&path) {
        return vec![];
    }
    let (_, unread) = declarations(&[(source, file_id_of(&path))]).remove(0);
    if !unread.is_empty() {
        return unread;
    }
    // The prelude is checked as the compiler is built.
    if is_bundled(&path) {
        let laid = format(source).ok();
        let error = laid.and_then(|laid| format_error(source, &laid, file_id_of(&path)));
        return error.into_iter().collect();
    }
    match load_open(&path, source) {
        Ok(loaded) => { checker::check_loaded(&loaded).into_iter() }
            .filter(|e| is_in(e, &path))
            .collect(),
        Err(error) if is_in(&error, &path) => vec![error],
        // Another file stops the reading: the open one says which.
        Err(error) => {
            let other = crate::error::file_path(error.span().file).unwrap_or_default();
            let message = format!("`{other}`: {}", error.message());
            let span = Default::default();
            vec![CanonError::CheckError { message, span }]
        }
    }
}

/// Whether `error` is in the file at `path`, or in none.
fn is_in(error: &CanonError, path: &Path) -> bool {
    let file = error.span().file;
    file == 0 || crate::error::file_path(file).is_some_and(|p| Path::new(&p) == path)
}

/// The next message of the editor, or nothing when it is gone.
fn read(reader: &mut impl BufRead) -> Option<String> {
    let mut length = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            return None;
        }
        match header.trim() {
            "" => break,
            header => {
                let said = header.strip_prefix("Content-Length:");
                length = said
                    .and_then(|length| length.trim().parse().ok())
                    .or(length);
            }
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// Sends `message`, unless there is none.
fn send(message: &str) {
    if !message.is_empty() {
        let mut out = io::stdout().lock();
        let _ = write!(out, "Content-Length: {}\r\n\r\n{message}", message.len());
        let _ = out.flush();
    }
}
