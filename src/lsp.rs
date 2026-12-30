//! `canon lsp`: the language server, over stdin and stdout. What a message
//! asks for and what is answered are `canonc`'s to say
//! (`canonc/src/editor/`); here are the messages, the open files, and what
//! the compiler finds in them.

use crate::codegen::canonc::said;
use crate::host::{Fault, Host};
use crate::loader::{is_bundled, is_packaged, wits_of, BundledFile, PRELUDE};
use crate::prelude;
use crate::reading::{sheets, unbound};
use crate::score::played;
use crate::written::{format, strayed, unread};
use std::collections::HashMap;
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
    let near = Host::holding(path, source).told("near", path);
    let near = unbound(&near);
    let part = |nth: usize| near.get(nth).copied().unwrap_or_default().to_string();
    let row = |file: &BundledFile| sheets([&sheets([file.abs_path, PRELUDE, file.path])[..]]);
    // A binding is declared in the WIT it comes from.
    let wits = (errand == "definition").then(|| wits_of(path));
    let place = path.to_string_lossy();
    let slots = vec![
        sheets([errand, message, &place, &part(0)]),
        source.to_string(),
        part(1),
        part(2),
        prelude::files().iter().map(row).collect(),
        sheets(prelude::files().iter().map(|file| file.written)),
        wits.unwrap_or_default(),
    ];
    played("sight", slots)
}

/// What is wrong in `source`, the text of the file at `path`, a line from 0,
/// two columns and a message each.
fn faults(source: &str, path: &Path) -> String {
    let each = check(source, path).into_iter().map(|fault| {
        let from = fault.column.saturating_sub(1) as usize;
        let to = from + fault.length.max(1);
        let line = fault.line.saturating_sub(1).to_string();
        sheets([
            &line[..],
            &from.to_string(),
            &to.to_string(),
            &fault.message,
        ])
    });
    each.collect()
}

/// What `canon check` says of `source`, the text of the file at `path`:
/// every declaration that does not read, or else what the program gets
/// wrong. A file with no entry is checked as a library's.
fn check(source: &str, path: &Path) -> Vec<Fault> {
    let path = path.canonicalize().unwrap_or(path.to_path_buf());
    // What is fetched or generated is not the reader's to repair.
    if is_packaged(&path) {
        return vec![];
    }
    let unread = unread(source);
    if !unread.is_empty() {
        return unread;
    }
    // The prelude is checked as the compiler is built.
    if is_bundled(&path) {
        return strayed(source).into_iter().collect();
    }
    let faults = Host::holding(&path, source).faults("part", &path);
    let is_here = |fault: &Fault| fault.path.is_empty() || Path::new(&fault.path) == path;
    // Another file stops the reading: the open one says which.
    if let [fault] = &faults[..] {
        if !is_here(fault) {
            let message = format!("`{}`: {}", fault.path, fault.message);
            return vec![Fault {
                message,
                ..Fault::default()
            }];
        }
    }
    faults.into_iter().filter(is_here).collect()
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
