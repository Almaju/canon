//! The self-hosted compiler (`canonc/`) parses every Canon program of
//! the repository into its tree — the standard library, the ecosystem
//! packages, the examples, the docs app, the tests and itself — leaving out only `tests/checker/fail/`, whose
//! programs are wrong on purpose. Given `tree` after the path, its entry
//! prints that tree back as tokens, one space after each, so the tree
//! holds every token of the source, in order, exactly when the printout
//! equals the source's own tokens.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Elements that never take a closing tag, so their opening tag does not
/// nest an HTML literal any deeper.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Copies the character at `i` (ASCII or not) and gives the index past it.
fn copied(src: &str, i: usize, out: &mut String) -> usize {
    let ch = src[i..].chars().next().expect("a character");
    out.push(ch);
    i + ch.len_utf8()
}

/// The index just past the string literal whose opening quote is at `i`.
fn closing_quote(b: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while b[j] != b'"' {
        j += if b[j] == b'\\' { 2 } else { 1 };
    }
    j + 1
}

/// The hole opening at `i` (a lone `{`), as the printer spells it: its
/// tokens inside `{ }`; and the index just past it.
fn hole(src: &str, i: usize) -> (String, usize) {
    let b = src.as_bytes();
    let mut j = i + 1;
    let mut depth = 1;
    while depth > 0 {
        match b[j] {
            b'"' => j = closing_quote(b, j) - 1,
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        j += 1;
    }
    (format!("{{{}}}", tokens(&src[i + 1..j - 1])), j)
}

/// The HTML literal opening at `i`, as the printer spells it: its text
/// verbatim with each hole's tokens; and the index just past its root
/// element.
fn markup(src: &str, mut i: usize) -> (String, usize) {
    let b = src.as_bytes();
    let mut out = String::new();
    let mut depth = 0;
    let mut quote = None;
    let mut tag: Option<String> = None;
    loop {
        let c = b[i];
        if c == b'{' && b[i + 1] == b'{' || c == b'}' && b[i + 1] == b'}' {
            out.push_str(&src[i..i + 2]);
            i += 2;
        } else if c == b'{' {
            let (h, j) = hole(src, i);
            out.push_str(&h);
            i = j;
        } else if let Some(name) = &tag {
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
            } else if c == b'"' || c == b'\'' {
                quote = Some(c);
            } else if c == b'>' {
                if b[i - 1] != b'/' && !VOID.contains(&name.as_str()) {
                    depth += 1;
                }
                tag = None;
                if depth == 0 {
                    out.push('>');
                    return (out, i + 1);
                }
            }
            i = copied(src, i, &mut out);
        } else if c == b'<' && (b[i + 1] == b'/' || b[i + 1] == b'!') {
            let j = src[i..].find('>').unwrap() + i + 1;
            out.push_str(&src[i..j]);
            if b[i + 1] == b'/' {
                depth -= 1;
                if depth == 0 {
                    return (out, j);
                }
            }
            i = j;
        } else {
            if c == b'<' && b[i + 1].is_ascii_alphanumeric() {
                let end = src[i + 1..]
                    .find(|ch: char| !ch.is_ascii_alphanumeric())
                    .unwrap()
                    + i
                    + 1;
                tag = Some(src[i + 1..end].to_ascii_lowercase());
            }
            i = copied(src, i, &mut out);
        }
    }
}

/// The source's tokens as the tree printer spells them: a string literal
/// whole, `->`, `=>` and `<-` as one token, an import's path as one, a run
/// of letters and digits as one (a decimal's fraction included), any
/// other character alone; a format string or an HTML literal as its text
/// with each hole's tokens inside `{ }`.
fn tokens(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'`' {
            out.push('`');
            i += 1;
            while b[i] != b'`' {
                if b[i] == b'\\' || b[i] == b'{' && b[i + 1] == b'{' {
                    out.push_str(&src[i..i + 2]);
                    i += 2;
                } else if b[i] == b'{' {
                    let (h, j) = hole(src, i);
                    out.push_str(&h);
                    i = j;
                } else {
                    i = copied(src, i, &mut out);
                }
            }
            out.push_str("` ");
            i += 1;
            continue;
        }
        if c == b'<' && b[i + 1].is_ascii_lowercase() {
            let (m, j) = markup(src, i);
            out.push_str(&m);
            out.push(' ');
            i = j;
            continue;
        }
        if src[i..].starts_with("<-") {
            out.push_str("<- ");
            i += 2;
            while b[i] == b' ' {
                i += 1;
            }
        }
        let word = |from: usize| {
            src[from..]
                .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .map_or(src.len(), |n| n + from)
        };
        let end = if out.ends_with("<- ") {
            src[i..]
                .find(|ch: char| ch.is_ascii_whitespace())
                .map_or(src.len(), |n| n + i)
        } else if c == b'"' {
            closing_quote(b, i)
        } else if src[i..].starts_with("->") || src[i..].starts_with("=>") {
            i + 2
        } else if c.is_ascii_alphanumeric() || c == b'_' {
            let end = word(i);
            if c.is_ascii_digit()
                && b.get(end) == Some(&b'.')
                && b.get(end + 1).is_some_and(u8::is_ascii_digit)
            {
                word(end + 1)
            } else {
                end
            }
        } else {
            i + 1
        };
        out.push_str(&src[i..end]);
        out.push(' ');
        i = end;
    }
    out
}

fn assert_round_trips(path: &Path) {
    // `canonc` compiled by the reference generator, which builds it
    // faster than it builds itself.
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .env("CANON_REFERENCE", "1")
        .args(["run", "canonc", path.to_str().expect("utf-8 path"), "tree"])
        .output()
        .expect("canon run canonc");
    assert!(
        out.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let printed = String::from_utf8(out.stdout).expect("utf-8 stdout");
    let source = std::fs::read_to_string(path).expect("read source");
    assert_eq!(
        printed.trim_end(),
        tokens(&source).trim_end(),
        "{}",
        path.display()
    );
}

/// Every `.can` file under `dir`, past build outputs and dependencies.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "build" | "fail") && !name.contains('@') {
                sources(&path, found);
            }
        } else if name.ends_with(".can") {
            found.push(path);
        }
    }
}

#[test]
fn canonc_parses_every_program() {
    let mut paths = Vec::new();
    for dir in ["canonc", "docs", "examples", "packages", "tests"] {
        sources(Path::new(dir), &mut paths);
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for chunk in paths.chunks(paths.len().div_ceil(threads)) {
            scope.spawn(|| chunk.iter().for_each(|path| assert_round_trips(path)));
        }
    });
}
