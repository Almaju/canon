//! Tests for the checker's *codegen-gap errors* — the hard rejections it
//! emits when a program reaches a feature the code generator doesn't
//! implement yet, keeping the accepted language and the implemented
//! language the same set (see the module comment in `src/checker/mod.rs`
//! and `docs/src/reference/codegen-gaps.md`).
//!
//! These live here rather than in the `.can` fixture layers because a
//! couple of the cases need a binding, which the loader reads in the files
//! of an interface alone, and the reachability boundary
//! (what is imported) needs direct control.

use canon::{checker, codegen::vendored_resolve};
use std::collections::BTreeSet;

mod common;
use common::parsed;

const SEED: &str = "wasi:random/insecure-seed@0.3.3";

/// The gaps that the program `own`, over `imported`, meets: both packed, with
/// bindings of the interface `urn`.
fn gap_errors(imported: &str, own: &str, urn: &str) -> Vec<String> {
    checker::check([imported, own], urn, vendored_resolve())
        .iter()
        .map(|e| e.message().to_string())
        .filter(|message| message.contains("codegen-gaps.md"))
        .collect()
}

#[test]
fn rejects_reachable_binding_codegen_cannot_read_back() {
    // `get-insecure-seed` returns `tuple<u64, u64>`, which only a named
    // `Int^2` reads back: spelled `Int`, a binding to it that the entry
    // reaches is rejected.
    let source = r#"
Nothing -> Seed
  "get-insecure-seed"

Run -> Nothing | Text
  Nothing when Seed() = 1
  Text = "no" when Seed() != 1

Seed = Int
"#;
    let own = parsed(source);

    let errors = gap_errors(";", &own, SEED);
    assert_eq!(errors.len(), 1, "expected one gap error, got: {errors:?}");
    assert!(
        errors[0].contains("get-insecure-seed") && errors[0].contains("codegen-gaps.md"),
        "error should name the binding and point to the doc page: {}",
        errors[0]
    );
}

#[test]
fn a_binding_to_a_type_that_holds_itself_is_refused() {
    let source = r#"
Nothing -> Seed
  "get-insecure-seed"

Run -> Nothing | Text
  Nothing when Seed() = 1
  Text = "no" when Seed() != 1

Seed = Int
"#;
    let own = parsed(source);
    let [is, holds] = ["t4:Seed;f1:3:Int;;", "t4:Seed;f1:3:Int;1:4:Seed;;"];
    assert!(own.contains(is), "{own}");
    let own = own.replace(is, holds);
    assert_eq!(gap_errors(";", &own, SEED).len(), 1);
}

#[test]
fn scalar_option_binding_is_fine() {
    let source = r#"
Nothing -> Perhaps | Nothing
  "read"

Perhaps = Int

Run -> Nothing | Text
  Nothing when Perhaps() = Nothing
  Text = "no" when Perhaps() = Perhaps
"#;
    let own = parsed(source);

    let errors = gap_errors(";", &own, "wasi:example/x");
    assert!(
        errors.is_empty(),
        "a scalar option return should not error, got: {:?}",
        errors
    );
}

#[test]
fn no_error_for_unreachable_binding() {
    // Same binding, but it's an *imported* item
    // that the entry never references — the file-granular loader pulls such
    // siblings in wholesale, and they must not error: a build compiles
    // only the reachable set.
    let imported = r#"
Nothing -> Seed
  "get-insecure-seed"

Seed = Int
"#;
    let errors = gap_errors(&parsed(imported), &parsed("Run -> Nothing\n"), SEED);
    assert!(
        errors.is_empty(),
        "an unreachable binding must not error, got: {:?}",
        errors
    );
}

#[test]
fn string_list_binding_is_fine() {
    // `List<String>` returns work — no error.
    let source = r#"
Lines = List(Text)

Nothing -> Lines
  "read"

Run -> Nothing | Text
  Nothing when Length(Lines()) = 0
  Text = "no" when Length(Lines()) != 0
"#;
    let own = parsed(source);

    let errors = gap_errors(";", &own, "wasi:example/x");
    assert!(
        errors.is_empty(),
        "a `List<String>` return should not error, got: {:?}",
        errors
    );
}

#[test]
fn rejects_reachable_stream_signature() {
    // A plain (non-extern) helper whose signature mentions `Stream<T>`:
    // codegen drops such imports, so reaching it fails to link.
    let source = r#"
Chunks = Stream(Int)
Counted = Int

Nothing -> Chunks
  Chunks = List()

Run -> Nothing | Text
  Nothing when Counted(Chunks()) = 1
  Text = "no" when Counted(Chunks()) != 1

Stream(Int) -> Counted
  Counted = 1
"#;
    let own = parsed(source);
    let errors = gap_errors(";", &own, "");
    assert_eq!(
        errors.len(),
        1,
        "expected one Stream gap error, got: {:?}",
        errors
    );
    assert!(
        errors[0].contains("Stream(T)"),
        "error should name the Stream gap: {}",
        errors[0]
    );
}

/// Every gap the checker names (`does not implement … yet`) is a heading of
/// `docs/src/reference/codegen-gaps.md`.
#[test]
fn every_gap_is_documented() {
    let doc = std::fs::read_to_string("docs/src/reference/codegen-gaps.md")
        .expect("codegen-gaps.md should exist");
    let documented: BTreeSet<&str> = doc.lines().filter_map(|l| l.strip_prefix("## ")).collect();
    let rules = ["coils", "dammed", "moorings"].map(|name| {
        std::fs::read_to_string(format!("canonc/src/checked/{name}.can")).expect("the rule reads")
    });
    let named: BTreeSet<&str> = (rules.iter())
        .flat_map(|rule| rule.split("does not implement ").skip(1))
        .filter_map(|said| said.split_once(" yet, "))
        .map(|(gap, _)| gap)
        .collect();
    assert_eq!(named.len(), 3, "{named:?}");
    assert!(named.is_subset(&documented), "{named:?}");
}

/// The WIT shapes `canon install` refuses to bind never enter the accepted
/// language, so the checker has nothing to reject — but the skip reasons
/// are part of the same contract. Pin that each one is documented on the
/// gaps page alongside the checker-rejected features.
#[test]
fn every_install_skip_is_documented() {
    let doc = std::fs::read_to_string("docs/src/reference/codegen-gaps.md")
        .expect("codegen-gaps.md should exist");
    for skip in ["async", "parameter", "already names another declaration"] {
        assert!(
            doc.contains(skip),
            "`canon install` skip reason `{skip}` is missing from \
             docs/src/reference/codegen-gaps.md"
        );
    }
}
