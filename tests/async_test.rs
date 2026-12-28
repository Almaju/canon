//! What a binding says its host gives later, or piece by piece.

use canon::ast::{resolve_new_syntax, Module};
use canon::checker;

/// `source` read as a file of the bindings of `canon:builtins/x`.
fn parse(source: &str) -> Module {
    let mut module = canon::syntax::module(source, 0, &|_: &str| vec![]).expect("the source reads");
    canon::loader::apply_bindings(&mut module.items, Some("canon:builtins/x@0.1.0"));
    resolve_new_syntax(&mut module);
    let mut wit = canon::codegen::vendored_resolve().clone();
    wit.push_str(
        "x.wit",
        "package canon:builtins@0.1.0;\n\ninterface x {\n    fetched: async func() -> string;\n    ticked: func(s: stream<s64>) -> string;\n}\n",
    )
    .expect("the test WIT parses");
    module.wit = Some(std::sync::Arc::new(wit));
    module
}

const FETCHED: &str = "Fetched = Text\n\nNothing -> Future(Fetched)\n  \"fetched\"\n";

#[test]
fn a_type_to_come_is_a_type() {
    let module = parse(&format!("{FETCHED}\nFetched() = \"fetched\"\n"));
    let errors = checker::check(&module, 0);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_stream_is_a_known_gap() {
    let source = "Ticked = Text\n\nStream(Int) -> Ticked\n  \"ticked\"\n\nTold = Text\n\nStream(Int) -> Told\n  Told = Text(Ticked(Stream))\n\n1 = 1\n";
    let module = parse(source);
    let errors = checker::check(&module, 0);
    let is_gap = |e: &canon::error::CanonError| e.message().contains("codegen-gaps.md");
    assert!(errors.iter().any(is_gap), "{errors:?}");
}
