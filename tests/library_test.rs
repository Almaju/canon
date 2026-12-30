//! A library — a package with no entry — builds to a component
//! exporting its constructors as the WIT interface
//! `canon:<package>/<package>`, which a host that is not Canon calls.
//! `tests/fixtures/libraries/palette` exercises each WIT shape: an enum,
//! a record, a variant whose payloads join, a list (and one built with a
//! lambda), a result, families
//! and a name a type takes, and an export that may block.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use wasmtime::component::Val;

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

const INTERFACE: &str = "canon:palette/palette";

/// The fixture built once, in a scratch copy: its `.wasm` and `.wit`.
fn built() -> &'static (Vec<u8>, String) {
    static BUILT: OnceLock<(Vec<u8>, String)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let package = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("library/palette");
        let _ = fs::remove_dir_all(&package);
        fs::create_dir_all(package.join("src")).expect("create scratch package");
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/libraries/palette/src");
        for entry in fs::read_dir(fixture).expect("read fixture") {
            let path = entry.expect("fixture entry").path();
            fs::copy(&path, package.join("src").join(path.file_name().unwrap()))
                .expect("copy fixture");
        }
        let out = Command::new(canon_bin())
            .arg("build")
            .arg(&package)
            .output()
            .expect("run canon build");
        assert!(
            out.status.success(),
            "canon build failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let wasm = fs::read(package.join("build/palette.wasm")).expect("read component");
        let wit = fs::read_to_string(package.join("build/palette.wit")).expect("read world");
        (wasm, wit)
    })
}

fn call(func: &str, args: &[Val]) -> Val {
    canon::runtime::call_export(&built().0, INTERFACE, func, args)
        .unwrap_or_else(|e| panic!("{func}: {e:?}"))
        .unwrap_or_else(|| panic!("{func} returned nothing"))
}

fn string(s: &str) -> Val {
    Val::String(s.into())
}

fn swatch(name: &str, shade: &str) -> Val {
    Val::Record(vec![
        ("name".into(), string(name)),
        ("shade".into(), Val::Enum(shade.into())),
    ])
}

#[test]
fn the_world_exports_the_constructors_as_its_interface() {
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/libraries/palette.wit");
    let wit = &built().1;
    if std::env::var_os("CANON_UPDATE_FIXTURES").is_some() {
        fs::write(&golden, wit).expect("write golden");
    }
    assert_eq!(wit, &fs::read_to_string(&golden).expect("read golden"));
}

#[test]
fn the_component_says_the_types_that_its_wit_does() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("library-types");
    fs::create_dir_all(&dir).expect("create the folder");
    let (wasm, wit) = built();
    fs::write(dir.join("palette.wasm"), wasm).expect("write the component");
    fs::write(dir.join("palette.wit"), wit).expect("write its world");
    let bound = |name: &str| {
        let files = canon::bindgen::generate_from_path(&dir.join(name)).expect("bind it");
        let files = files.into_iter().map(|f| (f.relative_path, f.content));
        let own = files.filter(|(path, _)| path.starts_with("canon/"));
        own.collect::<std::collections::BTreeMap<_, _>>()
    };
    assert!(!bound("palette.wit").is_empty());
    assert_eq!(bound("palette.wasm"), bound("palette.wit"));
}

#[test]
fn an_enum_passes_both_ways() {
    assert_eq!(call("name", &[Val::Enum("dark".into())]), string("dark"));
    assert_eq!(
        call("shade-from-name", &[string("light")]),
        Val::Result(Ok(Some(Box::new(Val::Enum("light".into())))))
    );
}

#[test]
fn a_function_is_exported_under_its_name() {
    assert_eq!(
        call("titled", &[string("Zed"), string("Dr")]),
        string("Dr Zed")
    );
}

#[test]
fn an_err_comes_back_as_the_results_err() {
    assert_eq!(
        call("shade-from-name", &[string("teal")]),
        Val::Result(Err(Some(Box::new(string("no shade is named teal")))))
    );
}

#[test]
fn a_records_parts_pass_by_name() {
    assert_eq!(
        call("label-from-swatch", &[swatch("teal", "dark")]),
        string("teal on dark")
    );
    assert_eq!(
        call("swatch-from-name", &[string("teal")]),
        swatch("teal", "light")
    );
}

#[test]
fn a_variants_payloads_pass_through_their_joined_slots() {
    let paint = |case: &str, payload: Option<Val>| Val::Variant(case.into(), payload.map(Box::new));
    assert_eq!(
        call("label-from-paint", &[paint("mixed", Some(Val::S64(40)))]),
        string("40% mixed")
    );
    assert_eq!(
        call("label-from-paint", &[paint("named", Some(string("teal")))]),
        string("named teal")
    );
    assert_eq!(
        call("label-from-paint", &[paint("plain", None)]),
        string("plain")
    );
    assert_eq!(
        call("paint-from-name", &[string("teal")]),
        paint("named", Some(string("teal")))
    );
    assert_eq!(
        call("paint-from-name", &[string("plain")]),
        paint("plain", None)
    );
}

#[test]
fn a_list_of_records_passes_and_a_blocking_export_is_async() {
    assert!(built().1.contains("count-from-unit: async func() -> s64;"));
    let swatches = Val::List(vec![swatch("teal", "dark"), swatch("rose", "light")]);
    assert_eq!(call("count-from-swatches", &[swatches]), Val::S64(2));
    assert_eq!(call("count-from-unit", &[]), Val::S64(0));
}

#[test]
fn more_values_than_a_call_holds_pass_through_the_memory() {
    let address = |parts: [&str; 9]| {
        let names = [
            "city", "country", "door", "floor", "hall", "region", "road", "tower", "zone",
        ];
        let parts = names.iter().zip(parts);
        Val::Record(parts.map(|(n, p)| (n.to_string(), string(p))).collect())
    };
    let given = address(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    assert_eq!(
        call("moved", std::slice::from_ref(&given)),
        address(["b", "a", "c", "d", "e", "f", "g", "h", "i"])
    );
    assert_eq!(
        call("posted", &[given]),
        address(["a", "b", "0", "d", "e", "f", "g", "h", "i"])
    );
}

#[test]
fn a_list_built_with_a_lambda_passes() {
    let swatches = Val::List(vec![swatch("teal", "dark"), swatch("rose", "light")]);
    assert_eq!(
        call("names", &[swatches]),
        Val::List(vec![string("teal"), string("rose")])
    );
}

#[test]
fn a_library_has_nothing_to_run() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/libraries/palette");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&fixture)
        .output()
        .expect("run canon run");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is a library"));
}

/// What has no WIT shape stays out of the interface, each with why.
#[test]
fn a_constructor_with_no_wit_shape_is_left_out() {
    let package = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("library/shelf");
    let _ = fs::remove_dir_all(&package);
    fs::create_dir_all(package.join("src")).expect("create package");
    let source = r#"Author = Text
Book = Author & Pages
Books = Map(Int & Book)

Int -> Tree
  Tree = Leaf(Int)

Leaf = Int
Pages = Int
Shelf = Author & Books

Text -> Book
  Book = Book(Author = Text & Pages = 1)

Text -> Shelf
  Shelf = Shelf(Author = Text & Books = Map(Int & Book)())

Text -> URL
  URL = Text

Tree = Leaf | Twig
Twig = Author & Tree
URL = Text
"#;
    fs::write(package.join("src/shelf.can"), source).expect("write source");
    let out = Command::new(canon_bin())
        .arg("build")
        .arg(&package)
        .output()
        .expect("run canon build");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "note: not exported: Tree: `Tree` is recursive, which WIT is not\n\
         note: not exported: Shelf: `Map<Int, Book>` has no WIT name\n\
         note: not exported: URL: its name has no WIT spelling\n"
    );
    let wit = fs::read_to_string(package.join("build/shelf.wit")).expect("read world");
    assert!(
        wit.contains("book-from-text: func(text: string) -> book;"),
        "{wit}"
    );
    assert!(
        !wit.contains("shelf: func") && !wit.contains("tree: func"),
        "{wit}"
    );
}
