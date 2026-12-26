//! Tests that probe the *checker's API surface* directly — things
//! that can't be expressed as a single `.can` fixture because they
//! involve calling internal entry points with synthetic arguments.
//!
//! Positive and negative tests of plain source code belong in
//! `tests/checker/{ok,fail}/` and are exercised by
//! `tests/checker_fixtures.rs`. Reach for this file only when the
//! test needs one phase of the checker alone.

use canon::checker::{self, check_with_entry, lint_dead_code};
use canon::loader::{load_text, LoadResult};
use std::path::Path;

fn load(source: &str) -> LoadResult {
    load_text(Path::new("api.can"), source).expect("the program loads")
}

fn dead_code(source: &str) -> Vec<String> {
    let loaded = load(source);
    let errors = lint_dead_code(&loaded.module, loaded.entry_items_start);
    errors.iter().map(|e| e.message().to_string()).collect()
}

/// Sanity check: `check` (zero offset) and `check_with_entry(_, 0)`
/// are observationally identical on well-formed input.
#[test]
fn check_and_check_with_entry_zero_agree() {
    let loaded = load(
        r#"
Run -> 0 ! Output
  ! new Output = old Output then "hi"
"#,
    );
    let a = checker::check(&loaded.module);
    let b = check_with_entry(&loaded.module, 0);
    assert_eq!(format!("{:?}", a), format!("{:?}", b));
}

/// Dead-code lint: a passage never reached from the entry point is
/// flagged; everything reachable (transitively, including types named
/// in headers) is not.
#[test]
fn dead_code_lint_flags_unreachable_declarations() {
    let errors = dead_code(
        r#"
Greeting = Text

Greeting -> Shout
  Shout = "{Greeting}!"

Int -> Unread
  Unread = Int + 1

Run -> 0 ! Output
  ! new Output = old Output then Shout(Greeting = "hi")

Shout = Text
Unread = Int
"#,
    );
    assert_eq!(errors.len(), 1, "expected exactly one error: {errors:?}");
    assert!(
        errors[0].contains("`Unread`"),
        "the error should name the dead passage: {errors:?}"
    );
}

/// A choice named only in a header keeps its cases alive through its own
/// definition (Level -> High/Low).
#[test]
fn dead_code_lint_walks_type_definitions() {
    let errors = dead_code(
        r#"
Described = Text
High = Int

Level -> Described
  Described = "some" when Level = (High | Low)

Level = High | Low
Low = Int

Run -> 0 ! Output
  ! new Output = old Output then Described(Level = High(1))
"#,
    );
    assert!(errors.is_empty(), "no dead code expected: {errors:?}");
}

/// Modules without an entry point (libraries) are not linted: every
/// public declaration is exported surface.
#[test]
fn dead_code_lint_skips_libraries() {
    let errors = dead_code(
        r#"
Helped = Int

Int -> Helped
  Helped = Int + 1
"#,
    );
    assert!(errors.is_empty(), "libraries are not linted: {errors:?}");
}

/// The passes read the program itself, not a text written from it: what
/// they say of a passage is where the source has it, in a file whose
/// laws ask for bodies too.
#[test]
fn a_piece_of_the_program_is_where_the_source_has_it() {
    let loaded = load(
        r#"
Fee = Int

List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)

Order -> Fee
  Fee = 0 when Order >= 50
  Fee = 5 when Order < 50

Order = Int

Run -> 0 ! Output
  ! new Output = old Output then Text(Fee(Order = 12))
"#,
    );
    let own = &loaded.module.items[loaded.entry_items_start..];
    let written: Vec<&str> = own
        .iter()
        .filter_map(|i| loaded.written(&i.span()))
        .collect();
    for header in ["Order -> Fee", "Run -> 0 ! Output"] {
        let is_there = written.iter().any(|w| w.starts_with(header));
        assert!(is_there, "`{header}` is not in {written:#?}");
    }
    let mut pieces: Vec<u32> = own.iter().map(|i| i.span().piece).collect();
    pieces.dedup();
    assert!(pieces.iter().all(|p| *p > 0), "{pieces:?}");
    assert!(
        pieces.iter().all(|p| loaded.pieces.contains_key(p)),
        "{pieces:?}"
    );
}
