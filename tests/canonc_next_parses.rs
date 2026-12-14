//! The rewrite of the self-hosted compiler (`canonc/next/`) parses every
//! program of `tests/canonc/` and the whole of the current `canonc` into
//! its tree. Its entry prints that tree back as tokens, one space after
//! each, so the tree holds every token of the source, in order, exactly
//! when the printout equals the source's own tokens.

use std::path::Path;
use std::process::Command;

/// The source's tokens as the tree printer spells them: a string literal
/// whole, `->` and `=>` as one token, a run of letters and digits as one,
/// any other character alone; a format string as its text with each
/// hole's tokens inside `{ }`.
fn tokens(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'`' {
            out.push('`');
            i += 1;
            while b[i] != b'`' {
                if b[i] == b'{' && b[i + 1] == b'{' {
                    out.push_str("{{");
                    i += 2;
                } else if b[i] == b'{' {
                    let mut j = i + 1;
                    let mut depth = 1;
                    while depth > 0 {
                        match b[j] {
                            b'"' => j = src[j + 1..].find('"').unwrap() + j + 1,
                            b'{' => depth += 1,
                            b'}' => depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                    out.push('{');
                    out.push_str(&tokens(&src[i + 1..j - 1]));
                    out.push('}');
                    i = j;
                } else {
                    out.push(b[i] as char);
                    i += 1;
                }
            }
            out.push_str("` ");
            i += 1;
        } else {
            let end = if c == b'"' {
                src[i + 1..].find('"').unwrap() + i + 2
            } else if src[i..].starts_with("->") || src[i..].starts_with("=>") {
                i + 2
            } else if c.is_ascii_alphanumeric() || c == b'_' {
                i + src[i..]
                    .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .unwrap_or(src.len() - i)
            } else {
                i + 1
            };
            out.push_str(&src[i..end]);
            out.push(' ');
            i = end;
        }
    }
    out
}

fn assert_round_trips(path: &Path) {
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(["run", "canonc/next", path.to_str().expect("utf-8 path")])
        .output()
        .expect("canon run canonc/next");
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

#[test]
fn canonc_next_parses_the_canonc_corpus() {
    let mut paths: Vec<_> = std::fs::read_dir("tests/canonc")
        .expect("tests/canonc")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "can"))
        .collect();
    paths.sort();
    for path in paths {
        assert_round_trips(&path);
    }
}

#[test]
fn canonc_next_parses_canonc() {
    assert_round_trips(Path::new("canonc/src/compiled.can"));
}
