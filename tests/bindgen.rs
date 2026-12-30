//! End-to-end tests for `canon bindgen`.
//!
//! Each test feeds a `.wit` fixture from `tests/fixtures/wit/` through
//! `canon::bindgen::generate_from_path` and asserts on the produced
//! Canon source. The source is then formatted, to make sure it is valid
//! and canonical.

use std::path::Path;

use canon::bindgen;
use canon::written::format;

/// The generated source reads, and is written as the formatter would.
fn parse_canon(source: &str) {
    let formatted = format(source).expect("generated source should parse cleanly");
    assert_eq!(source, formatted);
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
    // vendored path.
    assert!(
        !f.content.contains("bindings \""),
        "bindgen should not emit the bindings header anymore:\n{}",
        f.content
    );
    assert!(
        !f.content.contains("extern Wasm"),
        "bindgen should not emit per-function `extern Wasm` anymore",
    );
    // Each function is a string-anchored anonymous constructor keyed by a
    // minted result newtype (`now -> instant` mints `Now = Instant`),
    // whose body names the WIT fragment verbatim.
    assert!(f.content.contains("Now = Instant"));
    assert!(f
        .content
        .contains("Nothing -> Now ! MonotonicClock\n  \"now\"\n"));
    assert!(f.content.contains("GetResolution = Duration"));
    assert!(f
        .content
        .contains("Nothing -> GetResolution ! MonotonicClock\n  \"get-resolution\"\n"));

    // Alphabetical ordering by constructed type: GetResolution < Now.
    let g = f
        .content
        .find("Nothing -> GetResolution ! MonotonicClock")
        .unwrap();
    let n = f.content.find("Nothing -> Now ! MonotonicClock").unwrap();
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
        "Nothing -> Counter\n  \"[constructor]counter\"\n",
        "Current = Int",
        "Counter -> Current\n  \"[method]counter.current\"\n",
        "Increment = Nothing",
        "Counter -> Increment\n  \"[method]counter.increment\"\n",
        "Zero = Counter",
        "Nothing -> Zero\n  \"[static]counter.zero\"\n",
        "Gauge -> Consume ! Handles\n  \"consume\"\n",
        "Nothing -> Tick ! Handles\n  \"tick\"\n",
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
    assert!(f
        .content
        .contains("Color from demo.sink.kitchen-sink.color"));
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
        &["Point = X & Y", "X = Float", "Y = Float"],
    );
    // Enums: choices whose cases carry nothing.
    parts("color/main.can", &["Color = Blue | Green | Red"]);
    // Variants: data-carrying arms are newtypes of their payload.
    parts(
        "shape/main.can",
        &[
            "Shape = Circle | Empty | Rectangle",
            "Circle = Float",
            "Rectangle = Point",
        ],
    );
    // Flags: a product of Bool newtypes.
    parts(
        "style/main.can",
        &["Style = Bold & Italic & Underline", "Bold = Bool"],
    );

    // Pure alias.
    assert!(f.content.contains("ColorList = List(Color)"));

    // The values of a tuple of one type are told apart by their place.
    assert!(
        f.content.contains("Triple = Float 1 & Float 2 & Float 3"),
        "a tuple of one type numbers its values:\n{}",
        f.content
    );

    // A function with no parameters is given nothing, and touches its interface.
    assert!(f.content.contains("Reset = Nothing"));
    assert!(f
        .content
        .contains("Nothing -> Reset ! KitchenSink\n  \"reset\"\n"));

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
    assert!(f.content.contains("ReadBytes = List(Int)"));
    assert!(f
        .content
        .contains("Int -> ReadBytes ! Shapes\n  \"read-bytes\"\n"));
    // Wide list element.
    assert!(f.content.contains("ReadWords = List(Int)"));
    // Scalar option payloads, wide and narrow.
    assert!(f.content.contains("PeekValue = Int | Nothing"));
    assert!(f.content.contains("PeekFlag = Int | Nothing"));

    assert!(f.content.contains("ReadPairs = List(Pair)"));
    assert!(f.content.contains("PeekPair = Nothing | Pair"));

    // A bare `result` refuses without a word: its answer may be missing.
    assert!(f.content.contains("SyncAll = Nothing"));
    assert!(f
        .content
        .contains("Nothing -> SyncAll | Nothing ! Shapes\n  \"sync-all\"\n"));

    parse_canon(&f.content);
}

/// What binding a folder of `files` gives: the texts, or the refusal.
fn bound(name: &str, files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let files = bindgen::generate_from_path(&root)?;
    Ok(files.into_iter().map(|file| file.content).collect())
}

#[test]
fn a_package_is_a_folder_with_what_it_uses() {
    let texts = bound(
        "wit-folder",
        &[
            (
                "a.wit",
                "interface x {\n  use shop:till/coins.{coin};\n  f: func(a: coin) -> string;\n}\n",
            ),
            ("b.wit", "package shop:desk@1.0.0;\n"),
            (
                "deps/till/till.wit",
                "package shop:till;\n\ninterface coins {\n  type coin = u32;\n}\n",
            ),
        ],
    );
    let texts = texts.unwrap();
    assert!(
        texts.iter().any(|text| text.contains("Coin -> F")),
        "{texts:?}"
    );
}

#[test]
fn a_name_that_nothing_declares_is_refused() {
    let of = |wit| bound("wit-stray", &[("a.wit", wit)]).unwrap_err();
    assert_eq!(
        of("package a:b@1.0.0;\n\ninterface x {\n  f: func(a: list<nope>) -> string;\n}\n"),
        "nothing declares `a:b/x@1.0.0.nope`"
    );
    assert_eq!(
        of("package a:b@1.0.0;\n\ninterface x {\n  use c:d/y.{t};\n  f: func(a: t);\n}\n"),
        "nothing declares `c:d/y.t`"
    );
}
