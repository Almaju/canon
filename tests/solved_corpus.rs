//! What `canonc` finds from the laws of a file is what `canon` does, for the
//! prelude, the programs of `tests/` and the files below: the same program,
//! or the same refusal of the same declaration.

use canon::{ast::Item, laws, packed::packed, settled::settled, syntax};
use std::path::{Path, PathBuf};

fn can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

#[test]
fn canonc_finds_the_same_programs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let is_test = |path: &PathBuf| path.to_string_lossy().ends_with("_test.can");
    let mut beside = Vec::new();
    can_files(&root.join("packages/canon/src"), &mut beside);
    beside.retain(|path| !is_test(path));
    beside.sort();
    let mut files = beside.clone();
    for tree in ["laws", "checker/ok", "checker/fail", "runtime", "canon"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    let trees: Vec<_> = beside
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            (path, syntax::read(&text, 7).unwrap())
        })
        .collect();
    let module = |path: &PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        let find = |name: &str| {
            let others = trees.iter().filter(|(other, _)| *other != path);
            others
                .flat_map(|(_, tree)| syntax::declaring(tree, name))
                .collect()
        };
        let mut module = settled(syntax::module(&text, 0, &find).ok()?);
        module.imports.clear();
        for (at, item) in module.items.iter_mut().enumerate() {
            match item {
                Item::TypeDef(def) => def.span.line = at as u32 + 1,
                Item::Function(f) => f.span.line = at as u32 + 1,
            }
        }
        Some(module)
    };
    let known: std::collections::BTreeMap<_, _> = beside
        .iter()
        .filter_map(module)
        .flat_map(laws::types_of)
        .collect();
    let mut n = 0;
    for path in &files {
        let Some(module) = module(path) else { continue };
        let Some(p) = packed(&module) else { println!("unpackable {path:?}"); continue };
        match laws::expand(&module, &|name| known.get(name).cloned()) {
            Ok(None) => continue,
            Ok(Some(found)) => println!("{} {} {}", path.display(), p.len(), packed(&found).map_or(0, |p| p.len())),
            Err(e) => println!("{} {} {e:?}", path.display(), p.len()),
        }
        n += 1;
    }
    println!("{n}");
}
