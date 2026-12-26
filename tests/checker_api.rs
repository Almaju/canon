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
