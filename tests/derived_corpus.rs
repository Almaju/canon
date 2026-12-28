//! What `canonc` derives from the shapes of a program (`canonc/src/derived/`)
//! is what `canon` does.

use canon::ast::{resolve_new_syntax, Item, Module};
use canon::spans::numbered;
use canon::{derive, packed, prelude, settled};
use common::{can_files, canonc_entered, declared};
use std::path::PathBuf;
use std::process::Command;

mod common;

const MAIN: &str = r#"Codecs & Displays & Equalities & Written from derived
Item & Items from canonc
Packed & Statement & Statements from core

Derivations = Text

Items & Paths -> Derivations | IoError ! Disk
  ! Derivations = "{
    Told(
      Items = (Displays(Items = (Items then Written) & Written)
         then Equalities(Items = (Items then Written) & Written)
         then Codecs(Items = (Items then Written) & Written))
    )
  }\u0000{Derivations(Items & Paths = Skipped(Paths & 1))}"
    when First(Paths) = Text
  ! Written = Parted(Items = Parsed(Source = Text(Read(File = Text)))) when First(Paths) = Text
  Derivations = "" when First(Paths) = Nothing
  Written = List() when First(Paths) = Nothing

Items -> Told
  Told = "{Packed(Statements = List(Items & (Item -> Statement = Statement(Item))))};"

Paths = List(Text)

Paths -> Items | IoError ! Disk
  ! Items = Parted(Items = Parsed(Source = Text(Read(File = Text)))) when First(Paths) = Text
  Items = List() when First(Paths) = Nothing

Run -> Nothing | Text ! Disk & Environment & Output
  ! new Output
    = old Output
        then Derivations(Items(Paths = Args(Environment)) & Paths = Skipped(Args(Environment) & 1))

Told = Text
"#;

#[test]
fn canonc_derives_the_same() {
    let canonc = canonc_entered("derived_corpus", MAIN);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for tree in ["canon", "checker/ok", "runtime"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    // The passages that no law leaves to be found.
    let program = |mut module: Module| {
        // An example is what a passage from nothing gives.
        for item in &mut module.items {
            if let Item::Function(f) = item {
                if f.sides().is_some() {
                    f.name.name = "Bool".to_string();
                    f.anonymous = true;
                }
            }
        }
        module
    };
    let mut library = Module {
        imports: Vec::new(),
        items: Vec::new(),
        span: packed::NOWHERE,
        wit: None,
    };
    for file in prelude::files().iter().filter(|f| !f.path.contains('@')) {
        let module = numbered(packed::unpacked(&prelude::told(file).laws), 0);
        library.items.extend(program(module).items);
    }
    let dir = canonc.parent().unwrap();
    let write = |name: &str, module: &Module| {
        let path = dir.join(name);
        std::fs::write(&path, packed::packed(module).expect("a program that packs")).unwrap();
        path
    };
    let start = settled::settled(library.clone()).items.len();
    let base = write("prelude.packed", &library);
    let programs: Vec<_> = { files.iter().zip(declared(&files, &[])) }
        .filter_map(|(path, module)| Some((path, program(module?))))
        .collect();
    let (mut derived, mut differing) = ([0; 3], 0);
    for programs in programs.chunks(40) {
        let given = programs.iter().enumerate();
        let given: Vec<_> = given
            .map(|(i, (_, module))| write(&format!("{i}.packed"), module))
            .collect();
        let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
        let ran = canon
            .arg("run")
            .arg(&canonc)
            .arg(&base)
            .args(&given)
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let said = String::from_utf8(ran.stdout).expect("utf-8");
        let said: Vec<&str> = said.split('\0').collect();
        assert_eq!(said.len(), programs.len() + 1, "one answer for each file");
        for ((path, module), said) in programs.iter().zip(said) {
            let mut whole = library.clone();
            whole.items.extend(module.items.clone());
            let mut whole = settled::settled(whole);
            resolve_new_syntax(&mut whole);
            let written = |i| i >= start;
            let kinds = [
                derive::shown(&whole.items, written),
                derive::equalities(&whole.items, written),
                derive::json_codecs(&whole.items, written),
            ];
            for (count, items) in derived.iter_mut().zip(&kinds) {
                *count += items.len();
            }
            let items = kinds.into_iter().flatten().flat_map(|d| d.items).collect();
            let expected = packed::packed(&Module {
                items,
                ..library.clone()
            })
            .unwrap();
            if expected != said {
                println!("{}\n  {expected}\n  {said}", path.display());
                differing += 1;
            }
        }
    }
    assert_eq!(differing, 0);
    assert!(
        derived.iter().all(|count| *count > 5),
        "only {derived:?} derived"
    );
}
