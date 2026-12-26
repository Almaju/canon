//! The one way to lay a source out, a phase of the compiler.

use super::{parser, printer, tree};
use crate::error::{CanonError, Result, Span};
use std::collections::BTreeMap;

/// `source` in canonical form.
pub fn format(source: &str) -> Result<String> {
    Ok(printer::print(&parser::parse(source, 0)?))
}

/// `source` in canonical form with its import lines replaced by
/// `imports` (`Name from path`), the lines the loader found the file
/// needs, which `canon check --fix` writes.
pub fn format_with_imports(source: &str, imports: &[String]) -> Result<String> {
    let mut file = parser::parse(source, 0)?;
    let mut by_path: BTreeMap<&str, Vec<(String, Span)>> = BTreeMap::new();
    for (name, path) in imports.iter().filter_map(|line| line.split_once(" from ")) {
        let names = by_path.entry(path).or_default();
        names.push((name.to_string(), Span::default()));
    }
    let each = by_path.into_iter().map(|(path, names)| tree::Import {
        names,
        path: path.to_string(),
    });
    file.imports = each.collect();
    Ok(printer::print(&file))
}

/// Formatting is a compiler phase: a divergence from canonical form is
/// a `FormatError`, the same standing as a lex, parse, or check error.
/// The canonical form is *defined* by the printer, so the
/// phase is the printer run against the written source — there is no
/// second rulebook to drift from it. Returns the error pointing at the
/// first place `source` diverges from its canonical form, or `None`
/// when the source is already canonical. A source that fails to parse
/// also returns `None`: the pipeline owns the better-located parse
/// diagnostic. `file` is the offending file's id (`error::file_id`).
pub fn format_error(source: &str, file: u32) -> Option<CanonError> {
    let canonical = format(source).ok()?;
    if canonical == source {
        return None;
    }
    Some(CanonError::FormatError {
        message: format!(
            "not canonically formatted: run `canon check --fix`, which writes\n{}",
            divergence_diff(source, &canonical)
        ),
        span: divergence_span(source, &canonical).with_file(file),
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
