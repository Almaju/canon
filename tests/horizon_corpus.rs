//! What `canonc` makes of each file of a program, seeing what the others
//! declare, is what `canon` does.

use canon::ast::{Item, Module};
use canon::codegen::canonc::said;
use canon::error::file_path;
use canon::loader::{bundled_package, load_module, LoadResult, PRELUDE};
use canon::{deps, install, packed};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Every file under `dir` that may declare a name, in the loader's order.
fn shelved(dir: &Path, is_own: bool, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    entries.sort();
    // Its files, then its folders from the last.
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    for path in files.into_iter().chain(folders.into_iter().rev()) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            let is_left = name.starts_with('.') || name.contains('@');
            if !is_own || !(is_left || ["bindgen", "target"].contains(&&name[..])) {
                shelved(&path, is_own, out);
            }
        } else if name.ends_with(".can") || name.ends_with(".md") {
            out.push(path);
        }
    }
}

struct Universe {
    label: String,
    owner: String,
    /// The package, the path in it and the path on disk of each file.
    files: Vec<(String, String, PathBuf)>,
    /// What each file declares, packed, by its path in the package.
    programs: BTreeMap<String, String>,
}

/// What each file loaded declares, packed, by its path.
fn declared(result: &LoadResult) -> BTreeMap<String, String> {
    let mut files: BTreeMap<String, BTreeMap<u32, Item>> = BTreeMap::new();
    for (piece, item) in &result.pieces {
        let path = file_path(item.span().file).unwrap();
        if path.contains(" (derived ") {
            continue;
        }
        files
            .entry(path)
            .or_default()
            .insert(*piece, (**item).clone());
    }
    let packed = |items: BTreeMap<u32, Item>| {
        let module = Module {
            imports: vec![],
            items: items.into_values().collect(),
            span: packed::NOWHERE,
            wit: None,
        };
        packed::packed(&module).expect("a program that packs")
    };
    files
        .into_iter()
        .map(|(path, items)| (path, packed(items)))
        .collect()
}

/// The program at `entry`, and the files that it may name.
fn universe(entry: &Path, result: &LoadResult) -> Universe {
    let dir = entry.parent().unwrap();
    let project = install::find_project_root(dir);
    let owner = project.as_deref().unwrap_or(dir).file_name().unwrap();
    let src = project.as_ref().map(|root| root.join("src"));
    let src = src.filter(|src| dir.starts_with(src));
    let mut files = Vec::new();
    let root = src.clone().unwrap_or_else(|| dir.to_path_buf());
    let mut found = Vec::new();
    match &src {
        Some(src) => shelved(src, true, &mut found),
        // Programs side by side see the files that they name.
        None => {
            let sources = result.local_sources.iter().map(|s| s.path.clone());
            found.extend(sources.filter(|path| path.starts_with(&root)));
        }
    }
    for path in found {
        let place = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        files.push((String::new(), place, path.canonicalize().unwrap()));
    }
    if let Some(project) = &project {
        let mut found = Vec::new();
        shelved(&project.join("bindgen"), false, &mut found);
        for path in found {
            let place = path
                .strip_prefix(project)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            files.push((String::new(), place, path.canonicalize().unwrap()));
        }
    }
    if let Some(view) = deps::dir(dir).unwrap() {
        let mut found = Vec::new();
        shelved(&view, false, &mut found);
        for path in found {
            let at = path
                .strip_prefix(&view)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let mut parts = at.splitn(3, '/').skip(1);
            let name = parts.next().unwrap().split('@').next().unwrap();
            let place = parts.next().unwrap().to_string();
            files.push((name.to_string(), place, path.canonicalize().unwrap()));
        }
    }
    let declared = declared(result);
    let programs = files.iter().filter(|(origin, ..)| origin.is_empty());
    let programs = programs.filter_map(|(_, place, path)| {
        let program = declared.get(&path.display().to_string())?;
        Some((place.clone(), program.clone()))
    });
    Universe {
        label: entry.display().to_string(),
        owner: owner.to_string_lossy().into_owned(),
        programs: programs.collect(),
        files,
    }
}

/// `texts` as `canonc` reads them side by side.
fn sheets<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let sheet = |text: &str| format!("{}:{text}", text.len());
    texts.into_iter().map(sheet).collect()
}

/// The texts of `sheets`.
fn unbound(mut sheets: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while let Some((len, rest)) = sheets.split_once(':') {
        let (sheet, rest) = rest.split_at(len.parse().unwrap());
        out.push(sheet);
        sheets = rest;
    }
    out
}

/// The files of `universe` that `canonc` makes something else of.
fn differences(universe: &Universe, library: &str) -> Vec<String> {
    let mut brief = sheets([&universe.owner[..]]);
    for (origin, place, path) in &universe.files {
        let text = std::fs::read_to_string(path).unwrap();
        brief += &sheets([&origin[..], place, &text]);
    }
    let said = said("survey", brief + library).unwrap_or_default();
    let own = universe
        .files
        .iter()
        .filter(|(origin, ..)| origin.is_empty());
    let told: BTreeMap<&String, &str> =
        own.map(|(_, place, _)| place).zip(unbound(&said)).collect();
    let mut out = Vec::new();
    for (place, program) in &universe.programs {
        let told = told.get(place).copied().unwrap_or("nothing");
        // What the laws of a file leave to find is of the solver.
        let laws = |program: &str| program.matches(";=").count();
        if laws(told) > laws(program) {
            continue;
        }
        let (canon, canonc) = (bare(&unnumbered(program, told)), bare(told));
        // Two values of one name may be told in either order.
        let sorted = |program: &str| {
            program
                .split(";;")
                .map(|piece| piece.trim_matches(';').to_string())
                .collect::<BTreeSet<_>>()
        };
        if sorted(&canon) != sorted(&canonc) {
            out.push(format!(
                "{} {place}\n  canon  {canon}\n  canonc {canonc}",
                universe.label
            ));
        }
    }
    out
}

#[test]
fn canonc_sees_the_same() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    let library = bundled_package(PRELUDE).unwrap().files.iter();
    let library = library.map(|file| sheets([PRELUDE, file.path, file.written]));
    let library: String = library.collect();
    let mut entries = Vec::new();
    for tree in ["canon", "checker/ok", "runtime"] {
        let files = std::fs::read_dir(root.join("tests").join(tree)).unwrap();
        let files = files.flatten().map(|entry| entry.path());
        let is_read = |path: &PathBuf| {
            // `canon` sees one type less in a program beside others.
            let is_left = path.ends_with("arrow_beside_imported_family.can");
            path.extension().is_some_and(|e| e == "can") && !is_left
        };
        entries.extend(files.filter(is_read));
    }
    for tree in ["examples", "tests/deps"] {
        for project in std::fs::read_dir(root.join(tree)).unwrap().flatten() {
            let files = ["src/main.can", "main.can"].map(|file| project.path().join(file));
            let is_whole = !project.file_name().to_string_lossy().starts_with("fail_");
            entries.extend(files.into_iter().filter(|path| is_whole && path.exists()));
        }
    }
    entries.extend(["docs/src/main.can", "canonc/src/feedback.can"].map(|path| root.join(path)));
    entries.sort();
    let universes: Vec<Universe> = entries
        .iter()
        .filter_map(|entry| Some(universe(entry, &load_module(entry).ok()?)))
        .collect();
    let differing: Vec<String> = std::thread::scope(|scope| {
        let some = universes.chunks(universes.len().div_ceil(4).max(1));
        let told = |some: &[Universe]| -> Vec<String> {
            { some.iter() }
                .flat_map(|universe| differences(universe, &library))
                .collect()
        };
        let runs: Vec<_> = some.map(|some| scope.spawn(move || told(some))).collect();
        runs.into_iter()
            .flat_map(|run| run.join().unwrap())
            .collect()
    });
    let whole: usize = universes.iter().map(|u| u.programs.len()).sum();
    let (some, all) = (differing.len(), differing.join("\n"));
    assert!(differing.is_empty(), "{some} of {whole} differ:\n{all}");
}

/// `program` without the number that `canon` gives to the second of two
/// values of one name: `5:Half2` is `4:Half`, where `told` has `Half@Side`.
fn unnumbered(program: &str, told: &str) -> String {
    let named = told
        .match_indices('@')
        .filter_map(|(at, _)| told[..at].rsplit(':').next());
    let named: BTreeSet<&str> = named
        .filter(|name| canon::ast::is_type_name(name))
        .collect();
    named
        .into_iter()
        .fold(program.to_string(), |program, name| {
            let (is, size) = (format!(":{name}"), name.len());
            (2..10).fold(program, |program, count| {
                let numbered = format!("{}:{name}{count}", size + 1);
                program.replace(&numbered, &format!("{size}{is}"))
            })
        })
}

/// `program` without what tells apart, in `canonc`, two values a passage
/// gives one name: `9:Half@Side` is `4:Half`.
fn bare(program: &str) -> String {
    let (mut out, mut rest) = (String::new(), program);
    while let Some(at) = rest.find('@') {
        let (before, name) = rest[..at].rsplit_once(':').unwrap_or_default();
        let start = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let size = before[start.len()..].parse().unwrap_or(0);
        let end = before.len() + 1 + size;
        match rest.get(end..) {
            Some(after) if end > at => {
                out += &format!("{start}{}:{name}", name.len());
                rest = after;
            }
            _ => {
                out += &rest[..=at];
                rest = &rest[at + 1..];
            }
        }
    }
    out + rest
}
