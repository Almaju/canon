//! Tests for the checker's *codegen-gap errors* — the hard rejections it
//! emits when a program reaches a feature the code generator doesn't
//! implement yet, keeping the accepted language and the implemented
//! language the same set (see the module comment in `src/checker/mod.rs`
//! and `docs/src/reference/codegen-gaps.md`).
//!
//! These live here rather than in the `.can` fixture layers because a
//! couple of the cases need a synthetic `extern` binding the loader
//! wouldn't produce from plain source, and the reachability boundary
//! (`entry_items_start`) needs direct control.

use canon::ast::{ExternWasm, Item, Module};
use canon::checker;
use std::collections::BTreeSet;

fn parse(source: &str) -> Module {
    let nothing = |_: &str| vec![];
    let mut module = canon::syntax::module(source, 0, &nothing).expect("the source reads");
    canon::ast::resolve_new_syntax(&mut module);
    module
}

/// Mark the named function as an `extern` binding, so gap detection treats
/// it as a binding declaration. Real binding files are recognised by path
/// and shape; a hand-authored fixture can't sit under a versioned package
/// dir, so we synthesize the flag directly.
fn mark_extern(module: &mut Module, fn_name: &str, path: &str) {
    for item in &mut module.items {
        if let Item::Function(f) = item {
            if f.receiver.as_ref().is_some_and(|r| r.name == fn_name) {
                f.extern_wasm = Some(ExternWasm {
                    path: path.to_string(),
                    is_async: false,
                });
            }
        }
    }
}

fn gap_errors(module: &Module, entry_items_start: usize) -> Vec<String> {
    checker::check(module, entry_items_start)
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
  Seed = 0

Run -> Nothing | Text
  Nothing when Seed() = 1
  Text = "no" when Seed() != 1

Seed = Int
"#;
    let mut module = parse(source);
    mark_extern(
        &mut module,
        "Seed",
        "wasi:random/insecure-seed@0.3.3#get-insecure-seed",
    );

    let errors = gap_errors(&module, 0);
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
  Seed = 0

Run -> Nothing | Text
  Nothing when Seed() = 1
  Text = "no" when Seed() != 1

Seed = Int
"#;
    let mut module = parse(source);
    let path = "wasi:random/insecure-seed@0.3.3#get-insecure-seed";
    mark_extern(&mut module, "Seed", path);
    for item in &mut module.items {
        if let Item::TypeDef(t) = item {
            let fields = ["Int", "Seed"].map(|name| canon::ast::TypeExpr::Named {
                name: name.to_string(),
                generics: vec![],
                span: t.span,
            });
            t.body = canon::ast::TypeExpr::Product {
                fields: fields.to_vec(),
                span: t.span,
            };
        }
    }
    assert_eq!(gap_errors(&module, 0).len(), 1);
}

#[test]
fn scalar_option_binding_is_fine() {
    let source = r#"
Nothing -> Perhaps | Nothing
  Perhaps = 1

Perhaps = Int

Run -> Nothing | Text
  Nothing when Perhaps() = Nothing
  Text = "no" when Perhaps() = Perhaps
"#;
    let mut module = parse(source);
    mark_extern(&mut module, "Perhaps", "wasi:example/x#read");

    let errors = gap_errors(&module, 0);
    assert!(
        errors.is_empty(),
        "a scalar option return should not error, got: {:?}",
        errors
    );
}

#[test]
fn no_error_for_unreachable_binding() {
    // Same binding, but it's an *imported* item (index < entry_items_start)
    // that the entry never references — the file-granular loader pulls such
    // siblings in wholesale, and they must not error: a build compiles
    // only the reachable set.
    let source = r#"
Nothing -> Seed
  Seed = 0

Seed = Int

Run -> Nothing
"#;
    let mut module = parse(source);
    mark_extern(
        &mut module,
        "Seed",
        "wasi:random/insecure-seed@0.3.3#get-insecure-seed",
    );

    // Everything before the entry is imported.
    let entry_start = module.items.len() - 1;
    let errors = gap_errors(&module, entry_start);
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
  Lines = List()

Run -> Nothing | Text
  Nothing when Length(Lines()) = 0
  Text = "no" when Length(Lines()) != 0
"#;
    let mut module = parse(source);
    mark_extern(&mut module, "Lines", "wasi:example/x#read");

    let errors = gap_errors(&module, 0);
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
    let module = parse(source);
    let errors = gap_errors(&module, 0);
    assert_eq!(
        errors.len(),
        1,
        "expected one Stream gap error, got: {:?}",
        errors
    );
    assert!(
        errors[0].contains("Stream<T>"),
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
    let rules = ["dammed", "moorings"].map(|name| {
        std::fs::read_to_string(format!("canonc/src/checked/{name}.can")).expect("the rule reads")
    });
    let named: BTreeSet<&str> = (rules.iter())
        .flat_map(|rule| rule.split("does not implement ").skip(1))
        .filter_map(|said| said.split_once(" yet, "))
        .map(|(gap, _)| gap)
        .collect();
    assert_eq!(named.len(), 2, "{named:?}");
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
