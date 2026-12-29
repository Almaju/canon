//! What a binding says its host gives later, or piece by piece.

use canon::checker;
use canon::error::CanonError;

mod common;

/// What is wrong in `source`, a file of the bindings of `canon:builtins/x`.
fn errors(source: &str) -> Vec<CanonError> {
    let mut wit = canon::codegen::vendored_resolve().clone();
    wit.push_str(
        "x.wit",
        "package canon:builtins@0.1.0;\n\ninterface x {\n    fetched: async func() -> string;\n    ticked: func(s: stream<s64>) -> string;\n}\n",
    )
    .expect("the test WIT parses");
    let own = common::parsed(source);
    checker::check([";", &own], "canon:builtins/x@0.1.0", &wit)
}

const FETCHED: &str = "Fetched = Text\n\nNothing -> Future(Fetched)\n  \"fetched\"\n";

#[test]
fn a_type_to_come_is_a_type() {
    let errors = errors(&format!("{FETCHED}\nFetched() = \"fetched\"\n"));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_stream_is_a_known_gap() {
    let source = "Ticked = Text\n\nStream(Int) -> Ticked\n  \"ticked\"\n\nTold = Text\n\nStream(Int) -> Told\n  Told = Text(Ticked(Stream))\n\n1 = 1\n";
    let errors = errors(source);
    let is_gap = |e: &CanonError| e.message().contains("codegen-gaps.md");
    assert!(errors.iter().any(is_gap), "{errors:?}");
}
