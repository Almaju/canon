//! What `canonc` derives from the shapes of a program (`canonc/src/derived/`)
//! is what `canon` does.

use canon::ast::{resolve_new_syntax, Item, Module};
use canon::{derive, packed, settled, syntax};
use common::{can_files, canonc_entered};
use std::path::PathBuf;
use std::process::Command;

mod common;

const MAIN: &str = r#"Codecs & Displays & Equalities & Written from derived
Items from canonc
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
    let is_test = |path: &PathBuf| path.to_string_lossy().ends_with("_test.can");
    let mut library = Vec::new();
    can_files(&root.join("packages/canon/src"), &mut library);
    library.retain(|path| !is_test(path));
    library.sort();
    let mut files = Vec::new();
    for tree in ["canon", "checker/ok", "runtime"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    let trees: Vec<_> = library
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            (path, syntax::read(&text, 7).unwrap())
        })
        .collect();
    // The passages that no law leaves to be found.
    let program = |path: &PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        let find = |name: &str| {
            let others = trees.iter().filter(|(other, _)| *other != path);
            others
                .flat_map(|(_, tree)| syntax::declaring(tree, name).cloned())
                .collect()
        };
        let mut module = syntax::module(&text, 0, &find).ok()?;
        module.imports.clear();
        // An example is what a passage from nothing gives.
        for item in &mut module.items {
            if let Item::Function(f) = item {
                if f.sides().is_some() {
                    f.name.name = "Bool".to_string();
                    f.anonymous = true;
                }
            }
        }
        Some(module)
    };
    let mut prelude = Module {
        imports: Vec::new(),
        items: Vec::new(),
        span: packed::NOWHERE,
        wit: None,
    };
    for path in &library {
        prelude
            .items
            .extend(program(path).into_iter().flat_map(|m| m.items));
    }
    let dir = canonc.parent().unwrap();
    let write = |name: &str, module: &Module| {
        let path = dir.join(name);
        std::fs::write(&path, packed::packed(module).expect("a program that packs")).unwrap();
        path
    };
    let start = settled::settled(prelude.clone()).items.len();
    let base = write("prelude.packed", &prelude);
    let programs: Vec<_> = files
        .iter()
        .filter_map(|path| Some((path, program(path)?)))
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
            let mut whole = prelude.clone();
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
                ..prelude.clone()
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
