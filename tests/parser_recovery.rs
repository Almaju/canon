//! Tests for the parser's error-recovery strategy. A single bad token
//! does not abort the whole parse: `parse_all` resynchronizes at the next
//! declaration and keeps going, so one file can report many syntax errors
//! at once. These can't be expressed as a `.can` fixture because they
//! assert on the *set* of errors, not a single golden `.stderr`.

use canon::syntax::parser::{parse, parse_all};
use canon::syntax::tree::{File, Item};

/// The names `file` declares: its types, and what its passages answer.
fn names(file: &File) -> Vec<&str> {
    let names = file.items.iter().filter_map(|item| match item {
        Item::Type(t) => Some(&t.name[..]),
        Item::Passage(p) => p.gives(),
        Item::Example(..) => None,
    });
    names.collect()
}

/// Two independent broken top-level definitions each surface their own
/// error, and the well-formed definition between them still parses.
#[test]
fn recovers_across_top_level_items() {
    let (file, errors) = parse_all("Foo = &\n\nBar = Text\n\nBaz = |\n", 0);
    assert_eq!(errors.len(), 2, "expected one error per broken definition");
    // The good definition in the middle survived recovery.
    assert_eq!(names(&file), ["Bar"]);
}

/// A broken law reports one error, and the passages on either side of its
/// own are still recovered, laws included.
#[test]
fn recovers_across_passages() {
    let src = "Bool -> Said\n  Said = \"a\" when Bool = False\n  Said = \"b\" when Bool = True\n\n\
               Int -> Broken\n  Broken = \"a\" when Int = 1\n  Broken = 1 2 3\n  Broken = \"c\" when Int = 2\n\n\
               Text -> Told\n  Told = Text\n";
    let (file, errors) = parse_all(src, 0);
    assert_eq!(errors.len(), 1, "expected exactly one error: {errors:?}");
    assert_eq!(errors[0].span().line, 7, "the error is at the broken law");
    assert_eq!(names(&file), ["Said", "Told"]);
    let laws = file.items.iter().map(|item| match item {
        Item::Passage(p) => p.laws.len(),
        _ => 0,
    });
    assert_eq!(laws.collect::<Vec<_>>(), [2, 1]);
}

/// Recovery is inert on a clean parse: no spurious errors, and the
/// file comes back intact.
#[test]
fn clean_source_yields_no_errors() {
    let (file, errors) = parse_all("Bool = False | True\n", 0);
    assert!(errors.is_empty(), "clean source produced {errors:?}");
    assert_eq!(file.items.len(), 1);
}

/// `parse` gives the *first* error encountered.
#[test]
fn parse_returns_first_error() {
    let err = parse("Foo = &\n\nBaz = |\n", 0).expect_err("should be an error");
    assert_eq!(err.span().line, 1, "first error should be the earliest one");
}
