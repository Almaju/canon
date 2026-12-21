//! End-to-end tests for `canon bindgen`.
//!
//! Each test feeds a `.wit` fixture from `tests/fixtures/wit/` through
//! `canon::bindgen::generate_from_path` and asserts on the produced
//! Canon source. The source is then re-parsed via the Canon lexer +
//! parser to make sure it's syntactically valid.

use std::path::Path;

use canon::bindgen;
use canon::lexer::Scanner;
use canon::parser::Parser;

fn parse_canon(source: &str) {
    let mut scanner = Scanner::new(source);
    let tokens = scanner
        .scan_tokens()
        .expect("generated source should lex cleanly");
    let mut parser = Parser::new(tokens);
    parser
        .parse()
        .expect("generated source should parse cleanly");
}

#[test]
fn monotonic_clock_roundtrip() {
    let path = Path::new("tests/fixtures/wit/monotonic-clock.wit");
    let files = bindgen::generate_from_path(path).expect("bindgen should succeed");
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert_eq!(
        f.relative_path, "wasi/clocks@0.3.3/monotonic-clock/main.can",
        "output lands in the vendored-package layout: the directory carries the pin"
    );
    assert!(f.skipped.is_empty(), "no items should be skipped");

    // Types and functions both present, alphabetical.
    assert!(f.content.contains("Duration = Int"));
    assert!(f.content.contains("Instant = Int"));
    // Bindgen emits bare function-type aliases and nothing else — no
    // header, no per-function marker. A binding file is recognized by
    // shape, and the loader derives each declaration's URN from the
    // vendored path. The URN also lives in
    // `EmittedFile.urn` for callers that need direct access.
    assert!(
        !f.content.contains("bindings \""),
        "bindgen should not emit the bindings header anymore:\n{}",
        f.content
    );
    assert!(
        !f.content.contains("extern Wasm"),
        "bindgen should not emit per-function `extern Wasm` anymore",
    );
    assert_eq!(f.urn, "wasi:clocks/monotonic-clock@0.3.3");
    // Each function is a string-anchored anonymous constructor keyed by a
    // minted result newtype (`now -> instant` mints `Now = Instant`),
    // whose body names the WIT fragment verbatim.
    assert!(f.content.contains("Now = Instant"));
    assert!(f
        .content
        .contains("MonotonicClock => Now {\n    \"now\"\n}"));
    assert!(f.content.contains("GetResolution = Duration"));
    assert!(f
        .content
        .contains("MonotonicClock => GetResolution {\n    \"get-resolution\"\n}"));

    // Alphabetical ordering by constructed type: GetResolution < Now.
    let g = f.content.find("MonotonicClock => GetResolution").unwrap();
    let n = f.content.find("MonotonicClock => Now").unwrap();
    assert!(g < n, "constructors should be alphabetical");

    parse_canon(&f.content);
}

#[test]
fn resources_bind_with_the_handle_as_an_input() {
    // A resource is a `Handle` newtype; its constructor constructs it,
    // a static binds like a free function, a method takes the handle
    // as one more input, all under their bare names.
    let path = Path::new("tests/fixtures/wit/resources.wit");
    let files = bindgen::generate_from_path(path).expect("bindgen should succeed");
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert_eq!(f.relative_path, "demo/resources@1.0.0/handles/main.can");
    assert!(f.skipped.is_empty(), "nothing is skipped: {:?}", f.skipped);
    for binding in [
        "Counter = Handle",
        "Gauge = Handle",
        "Unit => Counter {\n    \"[constructor]counter\"\n}",
        "Current = Int",
        "Counter => Current {\n    \"[method]counter.current\"\n}",
        "Increment = Unit",
        "Counter => Increment {\n    \"[method]counter.increment\"\n}",
        "Zero = Counter",
        "Unit => Zero {\n    \"[static]counter.zero\"\n}",
        "(Handles * Gauge) => Consume {\n    \"consume\"\n}",
        "Handles => Tick {\n    \"tick\"\n}",
    ] {
        assert!(
            f.content.contains(binding),
            "missing `{binding}`:\n{}",
            f.content
        );
    }

    parse_canon(&f.content);
}

#[test]
fn kitchen_sink_roundtrip() {
    let path = Path::new("tests/fixtures/wit/kitchen-sink.wit");
    let files = bindgen::generate_from_path(path).expect("bindgen should succeed");
    let file = |rel: &str| {
        files
            .iter()
            .find(|f| f.relative_path == format!("demo/sink@1.0.0/kitchen-sink/{rel}"))
            .unwrap_or_else(|| panic!("no `{rel}`"))
    };
    assert_eq!(files.len(), 5);
    let f = file("main.can");
    // A variant outside a list has no Canon value the lowering passes
    // as it (a list of enums does).
    for skipped in ["fn paint (parameter `target`", "fn centre (parameter `of`"] {
        assert!(
            f.skipped.iter().any(|s| s.contains(skipped)),
            "`{skipped}` expected among {:?}",
            f.skipped
        );
    }

    // A record, enum, variant or flags type is a module of its own,
    // declared with its parts — named as the WIT names them — in its
    // folder, and imported where it is used.
    assert!(f.content.contains("Color <- demo.sink.kitchen-sink.color"));
    let parts = |rel: &str, decls: &[&str]| {
        let t = file(rel);
        for decl in decls {
            assert!(t.content.contains(decl), "missing `{decl}`:\n{}", t.content);
        }
        parse_canon(&t.content);
    };
    // Records: field newtypes, so the product is composed of distinct
    // types (Canon's "alphabetical-distinct" rule).
    parts(
        "point/main.can",
        &["Point = X * Y", "X = Float", "Y = Float"],
    );
    // Enums: zero-data unions.
    parts(
        "color/main.can",
        &["Color = Blue + Green + Red", "Blue = Unit"],
    );
    // Variants: data-carrying arms are newtypes of their payload, the
    // others `Unit`.
    parts(
        "shape/main.can",
        &[
            "Shape = Circle + Empty + Rectangle",
            "Circle = Float",
            "Empty = Unit",
            "Rectangle = Point",
        ],
    );
    // Flags: a product of Bool newtypes.
    parts(
        "style/main.can",
        &["Style = Bold * Italic * Underline", "Bold = Bool"],
    );

    // Pure alias.
    assert!(f.content.contains("ColorList = List<Color>"));

    // Tuple of identical types collapses to the `T^N` repeat form
    // (rather than `Float * Float * Float`, which would violate the
    // distinct-types rule on products).
    assert!(
        f.content.contains("Triple = Float^3"),
        "tuple of identical types should emit `Float^3`:\n{}",
        f.content
    );

    // A function with no parameters takes only its interface's capability.
    assert!(f.content.contains("Reset = Unit"));
    assert!(f
        .content
        .contains("KitchenSink => Reset {\n    \"reset\"\n}"));

    parse_canon(&f.content);
}

#[test]
fn wasi_scalar_payload_returns_are_emitted() {
    // Codegen reads a result back from the WIT, so list and option
    // returns are emitted whatever their payload.
    let path = Path::new("tests/fixtures/wit/payloads.wit");
    let files = bindgen::generate_from_path(path).expect("bindgen should succeed");
    assert_eq!(files.len(), 2, "the interface and its `pair` record");
    let f = &files[0];

    // Narrow list element (`list<u8>`) — the `get-random-bytes` shape.
    assert!(f.content.contains("ReadBytes = List<Int>"));
    assert!(f
        .content
        .contains("(Shapes * Int) => ReadBytes {\n    \"read-bytes\"\n}"));
    // Wide list element.
    assert!(f.content.contains("ReadWords = List<Int>"));
    // Scalar option payloads, wide and narrow.
    assert!(f.content.contains("PeekValue = Option<Int>"));
    assert!(f.content.contains("PeekFlag = Option<Int>"));

    assert!(f.content.contains("ReadPairs = List<Pair>"));
    assert!(f.content.contains("PeekPair = Option<Pair>"));

    // Bare `result` returns are emitted (the mint aliases the absent ok
    // payload as `Unit`, so the constructor still returns a `Result`).
    assert!(f.content.contains("SyncAll = Unit"));
    assert!(f
        .content
        .contains("Shapes => Result<SyncAll, Unit> {\n    \"sync-all\"\n}"));

    parse_canon(&f.content);
}
