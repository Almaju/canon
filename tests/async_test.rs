//! `auto_await::transform`: a value of type `Future(T)` is awaited where a
//! `T` is asked for, and a source never says so.

use canon::ast::{resolve_new_syntax, Module};
use canon::checker::{self, auto_await};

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

/// How many values `source` waits for.
fn awaits(source: &str) -> usize {
    let mut module = parse(source);
    auto_await::transform(&mut module);
    let once = format!("{module:?}");
    auto_await::transform(&mut module);
    assert_eq!(once, format!("{module:?}"), "a value is awaited once");
    once.matches("Await {").count()
}

const FETCHED: &str = "Fetched = Text\n\nNothing -> Future(Fetched)\n  \"fetched\"\n";

#[test]
fn a_value_to_come_is_awaited_where_it_is_read() {
    let text = "Told = Int\n\nInt -> Told\n  Told = Length(Fetched())\n";
    assert_eq!(awaits(&format!("{FETCHED}\n{text}")), 1);
}

#[test]
fn a_value_to_come_is_awaited_where_its_type_is_taken() {
    let text = "Told = Text\n\nFetched & Int -> Told\n  Told = \"told\"\n\nInt -> Told\n  Told = Told(Fetched() & Int)\n";
    assert_eq!(awaits(&format!("{FETCHED}\n{text}")), 1);
}

#[test]
fn a_value_that_is_there_is_not_awaited() {
    let text = "Greeted = Text\n\nText -> Greeted\n  Greeted = \"hi\"\n\nTold = Int\n\nInt -> Told\n  Told = Length(Greeted(\"name\"))\n";
    assert_eq!(awaits(text), 0);
}

#[test]
fn a_refusal_to_come_is_awaited_before_it_climbs() {
    let source = "Failed = Text\n\nFetched = Text\n\nNothing -> Future(Fetched | Failed)\n  \"fetched\"\n\nTold = Int\n\nInt -> Told | Failed\n  Told = Length(Fetched())\n";
    assert_eq!(awaits(source), 1);
}

#[test]
fn a_type_to_come_is_a_type() {
    let mut module = parse(&format!("{FETCHED}\n1 = 1\n"));
    auto_await::transform(&mut module);
    let errors = checker::check(&module);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_stream_is_a_known_gap() {
    let source = "Ticked = Text\n\nStream(Int) -> Ticked\n  \"ticked\"\n\nTold = Int\n\nStream(Int) -> Told\n  Told = Length(Ticked(Stream))\n\n1 = 1\n";
    let mut module = parse(source);
    auto_await::transform(&mut module);
    let errors = checker::check(&module);
    let is_gap = |e: &canon::error::CanonError| e.message().contains("codegen-gaps.md");
    assert!(
        !errors.is_empty() && errors.iter().all(is_gap),
        "{errors:?}"
    );
}
