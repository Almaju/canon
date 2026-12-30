//! A declaration that does not read costs nothing to the others: one file can
//! report many errors at once, which an editor shows. These can't be expressed
//! as a `.can` fixture because they assert on the *set* of errors, not a
//! single golden `.stderr`.

mod common;

use canon::host::Fault;
use canon::written::unread;
use common::{declarations, Declaration, Kind};

fn read(source: &str) -> (Vec<Declaration>, Vec<Fault>) {
    (declarations(source), unread(source))
}

/// The names `items` declare: types, and what passages answer.
fn names(items: &[Declaration]) -> Vec<&str> {
    let names = items.iter().map(|item| match item.kind {
        Kind::Type => item.defines().expect("a type has a name"),
        _ => &item.answer,
    });
    names.collect()
}

/// Two independent broken top-level definitions each surface their own
/// error, and the well-formed definition between them still reads.
#[test]
fn recovers_across_top_level_items() {
    let (items, errors) = read("Foo = &\n\nBar = Text\n\nBaz = |\n");
    let lines: Vec<u32> = errors.iter().map(|e| e.line).collect();
    assert_eq!(lines, [1, 5], "one error per broken definition: {errors:?}");
    assert_eq!(names(&items), ["Bar"]);
}

/// A broken law reports one error, and the passages on either side of its
/// own are still recovered, laws included.
#[test]
fn recovers_across_passages() {
    let src = "Bool -> Said\n  Said = \"a\" when Bool = False\n  Said = \"b\" when Bool\n\n\
               Int -> Broken\n  Broken = \"a\" when Int = 1\n  Broken = 1 2 3\n  Broken = \"c\" when Int = 2\n\n\
               Text -> Told\n  Told = Text\n";
    let (items, errors) = read(src);
    assert_eq!(errors.len(), 1, "expected exactly one error: {errors:?}");
    assert_eq!(errors[0].line, 7, "the error is at the broken law");
    assert_eq!(names(&items), ["Said", "Told"]);
    let laws = items.iter().map(|item| item.text.lines().count() - 1);
    assert_eq!(laws.collect::<Vec<_>>(), [2, 1]);
}

/// Recovery is inert on a clean source: no spurious errors, and what it
/// declares comes back intact.
#[test]
fn clean_source_yields_no_errors() {
    let (items, errors) = read("Notes from book\n\nBool = False | True\n");
    assert!(errors.is_empty(), "clean source produced {errors:?}");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].gives, ["False", "True"]);
}
