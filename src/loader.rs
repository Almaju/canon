use crate::error::{CanonError, Result, Span};
use crate::prelude;
use crate::reading::{sheets, unbound, Filed, Shelf};
use crate::score::conducted;
use crate::stamped::Stamped;
use crate::written::{self, Laid};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};
use wit_parser::Resolve;

// ---------------------------------------------------------------------------
// Bundled packages
// ---------------------------------------------------------------------------
//
// The shipped packages are baked into the compiler binary at build time by
// `build.rs`, which walks `packages/` and emits a flat registry as
// `bundled_packages.rs` — drop a new file under `packages/<ns>/<pkg>/` and
// the next `cargo build` picks it up. Only the prelude (`canon`) is reached
// by name resolution; every other bundled package is a source for
// `canon add`, which copies it into a project's `src/`.

/// One package shipped with the compiler.
#[derive(Debug, Clone, Copy)]
pub struct BundledPackage {
    /// Canonical name, e.g. `"canon"` (the stdlib) or `"acme/http-kit"`, derived from the package's
    /// directory path under `packages/<namespace>/<package>/`.
    pub name: &'static str,
    /// Every `.can` file under the package root, sorted alphabetically by
    /// package-relative path.
    pub files: &'static [BundledFile],
    /// The package's `wit/` and `components/` files, vendored beside its
    /// sources by `canon add`; paths relative to the package root.
    pub assets: &'static [BundledAsset],
}

/// A non-source file of a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledAsset {
    /// Path relative to the package root, e.g. `"components/sqlite.wasm"`.
    pub path: &'static str,
    pub bytes: &'static [u8],
}

/// One file inside a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledFile {
    /// Path relative to the package root, e.g. `"wasi/clocks@0.3.3/monotonic-clock/main.can"`.
    /// Always uses `/` separators.
    pub path: &'static str,
    /// The file as it is written.
    pub written: &'static str,
    /// Build-time absolute path. Used by the LSP for go-to-definition when
    /// the binary is run against its source tree. For an installed binary
    /// this path won't exist on the user's filesystem; the LSP must cope
    /// (same caveat as the previous `CARGO_MANIFEST_DIR` baked-in path).
    pub abs_path: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/bundled_packages.rs"));

/// The one bundled package every program sees without vendoring it: the
/// standard library. Its names are global; the other bundled packages'
/// names reach a program only as its dependencies.
pub const PRELUDE: &str = "canon";

/// The prelude file whose source `path` is, when the compiler runs
/// beside its own source tree: `BundledFile::abs_path` is where
/// `build.rs` read the file, so a local candidate at that path is the
/// bundled file itself, not a second declaration of its names. The
/// prelude's tree is then checked and tested in place like any package
/// — its bindings still lifted, its versioned paths still URNs, because
/// the bundled copy is the one that loads. Only the prelude: a bundled
/// file resolves its references against the prelude alone, so an
/// ecosystem package's tree loads as the local files it is.
fn bundled_twin(path: &Path) -> Option<(&'static BundledPackage, &'static BundledFile)> {
    static TWINS: OnceLock<HashMap<PathBuf, (usize, usize)>> = OnceLock::new();
    let twins = TWINS.get_or_init(|| {
        let mut map = HashMap::new();
        for (pi, pkg) in BUNDLED_PACKAGES.iter().enumerate() {
            if pkg.name != PRELUDE {
                continue;
            }
            for (fi, file) in pkg.files.iter().enumerate() {
                if let Ok(abs) = Path::new(file.abs_path).canonicalize() {
                    map.insert(abs, (pi, fi));
                }
                // A `src/` file shadows its `bindgen/` twin in the bundle
                // (`build.rs`); on disk both exist, so the shadowed file
                // is the shadowing one too.
                let shadowed = Path::new(file.abs_path)
                    .to_string_lossy()
                    .strip_suffix(&format!("/src/{}", file.path))
                    .map(|root| format!("{root}/bindgen/{}", file.path));
                if let Some(abs) = shadowed.and_then(|p| Path::new(&p).canonicalize().ok()) {
                    map.entry(abs).or_insert((pi, fi));
                }
            }
        }
        map
    });
    let canonical = path.canonicalize().ok()?;
    let &(pi, fi) = twins.get(&canonical)?;
    Some((&BUNDLED_PACKAGES[pi], &BUNDLED_PACKAGES[pi].files[fi]))
}

/// Find a bundled package by its canonical name (`"canon"`).
pub fn bundled_package(name: &str) -> Option<&'static BundledPackage> {
    BUNDLED_PACKAGES.iter().find(|p| p.name == name)
}

/// Find a specific file inside a bundled package.
pub fn bundled_file(pkg: &BundledPackage, rel_path: &str) -> Option<&'static BundledFile> {
    pkg.files.iter().find(|f| f.path == rel_path)
}

// ---------------------------------------------------------------------------
// Module loading
// ---------------------------------------------------------------------------

/// The text of each example, by its file and its rank there.
pub type Examples = HashMap<(u32, usize), String>;

pub struct LoadResult {
    /// The WIT of the project's bindings, when it has some.
    pub wit: Option<Resolve>,
    /// What `canonc` makes of its files.
    pub stamped: Stamped,
    /// Every user-authored source file that contributed to this module,
    /// in load order. Bundled package files are deliberately excluded —
    /// they ship with the compiler and aren't the user's responsibility
    /// to format. The entry file is always the first element.
    pub local_sources: Vec<LoadedSource>,
    pub examples: Examples,
    /// Loaded from a package's `src/` folder rather than an entry file:
    /// a library, which needs no entry and builds to a component
    /// exporting its constructors.
    pub library: bool,
    /// Why no body follows from the laws of a file, reported once they are
    /// well typed: the rank of its block, that of a law and a message, or `""`.
    pub refusal: String,
}

/// A user-authored Canon source file as the loader saw it on disk.
/// Used by the pipeline to enforce canonical formatting (see
/// `enforce_format` in `main.rs`).
#[derive(Debug, Clone)]
pub struct LoadedSource {
    pub path: PathBuf,
    pub source: String,
    /// The source as `canon check --fix` shortens it, `""` when it has nothing
    /// to.
    pub shorter: String,
    /// The import lines the file needs, one per name it takes from outside
    /// its own folder and the prelude. The format phase reports a difference
    /// from those it has; `--fix` writes these.
    pub needs: String,
}

// ---------------------------------------------------------------------------
// The files a program may name
// ---------------------------------------------------------------------------

/// The path from `root` of every file under it that may declare a name, below
/// the folder `under`: a folder's files, then its folders from the last.
fn listed(root: &Path, under: &str, out: &mut String) {
    let entries = fs::read_dir(root.join(under));
    let mut entries: Vec<PathBuf> = { entries.into_iter().flatten().flatten() }
        .map(|e| e.path())
        .collect();
    entries.sort();
    let place = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        format!("{under}{name}")
    };
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    let is_read = |path: &&PathBuf| path.extension().is_some_and(|e| e == "can" || e == "md");
    for file in files.iter().filter(is_read) {
        *out += &sheets([&place(file)[..]]);
    }
    for folder in folders.iter().rev() {
        listed(root, &(place(folder) + "/"), out);
    }
}

/// Reads the files that `canonc` asks for, a folder and a path in it each:
/// where each one is, the file of the prelude it is and what stops it from
/// being read, then their texts.
fn read_files(asked: &[&str]) -> String {
    let (mut heads, mut texts) = (String::new(), String::new());
    for file in asked {
        let [folder, place] = unbound(file)[..] else {
            continue;
        };
        let path: PathBuf = [folder].into_iter().chain(place.split('/')).collect();
        let path = path.canonicalize().unwrap_or(path);
        let read = fs::read_to_string(&path);
        let fault = { read.as_ref().err() }
            .map(|err| format!("could not read `{}`: {err}", path.display()));
        let (package, place) =
            bundled_twin(&path).map_or(("", ""), |(package, file)| (package.name, file.path));
        let fault = fault.unwrap_or_default();
        heads += &sheets([&sheets([&path.to_string_lossy()[..], package, place, &fault])[..]]);
        texts += &sheets([&read.unwrap_or_default()[..]]);
    }
    sheets([&heads[..], &texts])
}

impl Shelf {
    /// The files that the program made of `entries`, side by side in the
    /// folder `dir`, may name, as `canonc` picks them
    /// (`canonc/src/shelf/shelf-movement.can`).
    fn around(dir: &Path, entries: &[(PathBuf, String)]) -> Result<Shelf> {
        let project = crate::install::find_project_root(dir);
        let src = project.as_ref().map(|root| root.join("src"));
        let src = src.filter(|src| dir.starts_with(src));
        let home = src.as_deref().unwrap_or(dir);
        let bindgen = project.as_ref().map(|root| root.join("bindgen"));
        let view = deps_of(dir)?.and_then(|view| view.canonicalize().ok());
        let owner = project.as_deref().unwrap_or(dir).file_name();
        let owner = owner.unwrap_or_default().to_string_lossy();
        let under: String = { dir.strip_prefix(home).into_iter().flatten() }
            .map(|folder| folder.to_string_lossy() + "/")
            .collect();
        let named = |path: Option<&PathBuf>| {
            path.map_or(String::new(), |path| path.to_string_lossy().into_owned())
        };
        let names = { entries.iter() }
            .map(|(path, _)| path.file_name().unwrap_or_default().to_string_lossy());
        let facts = [
            if src.is_none() { "loose" } else { "" }.into(),
            owner.clone(),
            home.to_string_lossy(),
            under.into(),
            named(bindgen.as_ref()).into(),
            named(view.as_ref()).into(),
        ];
        let facts: String = { facts.into_iter().chain(names) }
            .map(|fact| sheets([&fact[..]]))
            .collect();
        let tree = |root: Option<&PathBuf>| {
            let mut out = String::new();
            root.iter().for_each(|root| listed(root, "", &mut out));
            out
        };
        let slots = vec![
            facts,
            sheets(entries.iter().map(|(_, text)| &text[..])),
            tree(src.as_ref()),
            tree(bindgen.as_ref()),
            tree(view.as_ref()),
        ];
        let answer = conducted("shelf", slots, &mut |_, asked| read_files(asked));
        let parts = unbound(&answer);
        let ["shelf", files @ ..] = &parts[..] else {
            return Err(CanonError::CheckError {
                message: parts.last().unwrap_or(&"").to_string(),
                span: Span::default(),
            });
        };
        let mut starts = vec![0; entries.len()];
        let file = |(nth, file): (usize, &&str)| {
            let parts = unbound(file);
            let [path, origin, place, urn, entry, links, names, text] =
                parts[..].try_into().expect("a file has eight parts");
            if let Ok(entry) = entry.parse::<usize>() {
                starts[entry - 1] = nth + 1;
            }
            Filed {
                origin: origin.to_string(),
                place: place.to_string(),
                file: file_id_of(Path::new(path)),
                text: text.into(),
                path: path.into(),
                urn: urn.to_string(),
                links: links.to_string(),
                names: names.to_string(),
            }
        };
        Ok(Shelf {
            owner: owner.into_owned(),
            files: files.iter().enumerate().map(file).collect(),
            entries: starts,
        })
    }
}

/// The program that the entries of `shelf` start, whose bindings import the
/// `wit/` of the project `root`: its errors where the source has them.
fn loaded(
    shelf: &Shelf,
    root: Option<&Path>,
    [mode, families]: [&str; 2],
    library: bool,
) -> Result<LoadResult> {
    let parts = shelf.asked(mode, families)?;
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let [program, answer, blocks, owned, refusal, needed, traces, sources] = parts[..] else {
        unreachable!("a load has eight parts");
    };
    let bundled = shelf.bundled();
    let id = |rank: usize| match shelf.at(rank) {
        Some(file) => file.file,
        None => { rank.checked_sub(shelf.files.len() + 1) }
            .and_then(|nth| bundled.get(nth))
            .map_or(0, |file| bundled_file_id(file)),
    };
    let block = |line: &str| {
        let (rank, nth) = line.split_once(' ').unwrap_or((line, ""));
        let rank = rank.parse().unwrap_or(0);
        if nth.is_empty() {
            let text = shelf.at(rank).map(|file| file.text.clone());
            return (id(rank), text.unwrap_or_default());
        }
        let path = crate::error::file_path(id(rank)).unwrap_or_default();
        let made = crate::error::file_id(&format!("{path} (derived {nth})"));
        (made, "".into())
    };
    let stamped = Stamped {
        files: blocks.lines().map(block).collect(),
        traces: [traces, sources].map(str::to_string),
        ..Stamped::new(program.to_string(), answer.to_string())
    };
    let mut examples = HashMap::new();
    let mut local_sources = Vec::new();
    for [rank, shorter, texts] in unbound(owned).as_chunks::<3>().0 {
        let Some(file) = rank.parse().ok().and_then(|rank| shelf.at(rank)) else {
            continue;
        };
        for [rank, text] in unbound(texts).as_chunks::<2>().0 {
            let rank = rank.parse().ok();
            examples.extend(rank.map(|rank| ((file.file, rank), text.to_string())));
        }
        let berth = file.berth();
        let needs = needed.lines().filter_map(|line| line.split_once(' '));
        let needs = needs.filter(|(of, _)| *of == berth);
        local_sources.push(LoadedSource {
            path: file.path.clone(),
            source: file.text.to_string(),
            shorter: shorter.to_string(),
            needs: needs.map(|(_, line)| format!("{line}\n")).collect(),
        });
    }
    Ok(LoadResult {
        wit: project_wit(root)?,
        stamped,
        local_sources,
        examples,
        library,
        refusal: refusal.to_string(),
    })
}

impl LoadResult {
    /// The WIT its bindings resolve against: its project's, else the vendored
    /// WASI.
    pub fn wit(&self) -> &Resolve {
        let wit = self.wit.as_ref();
        wit.unwrap_or_else(|| crate::codegen::vendored_resolve())
    }

    /// Whether it is a web app.
    pub fn is_page(&self) -> bool {
        self.stamped.worlds.contains('p')
    }

    /// Whether it answers HTTP requests.
    pub fn is_server(&self) -> bool {
        self.stamped.worlds.contains('h')
    }

    /// The sources whose form is their author's, laid out: not those of `.md`
    /// assets, which the compiler writes, nor of dependencies, published as
    /// they stand; bundled packages are never in `local_sources`.
    pub fn laid(&self) -> Vec<(&LoadedSource, Laid)> {
        let is_own = |src: &&LoadedSource| {
            src.path.extension().is_none_or(|e| e != "md") && !is_packaged(&src.path)
        };
        let own: Vec<_> = self.local_sources.iter().filter(is_own).collect();
        let asked = own.iter().map(|src| {
            let file = file_id_of(&src.path);
            (
                &src.source[..],
                &src.shorter[..],
                Some(&src.needs[..]),
                file,
            )
        });
        let laid = written::laid(&asked.collect::<Vec<_>>());
        own.into_iter().zip(laid).collect()
    }
}

/// Loads the program entered at `entry`, or, where `entry` is a
/// package's `src/` folder, the library it holds: every file at the top
/// of the folder, its tests left out, is the entry.
pub fn load_module(entry: &Path) -> Result<LoadResult> {
    load_entry(entry, false)
}

/// Loads a test file, and what writes a number as a text: `canon test`
/// says what a failed example gives.
pub fn load_tests(entry: &Path) -> Result<LoadResult> {
    load_entry(entry, true)
}

/// Loads a single-file program held in memory rather than on disk —
/// the docs playground, where the source is a text area and there is no
/// filesystem to resolve against (`src/playground.rs`): it names what it
/// declares and the prelude. Nothing reads `path` — it is the name
/// diagnostics are reported against.
pub fn load_text(path: &Path, source: &str) -> Result<LoadResult> {
    let file = Filed {
        place: path.display().to_string(),
        file: file_id_of(path),
        text: source.into(),
        path: path.to_path_buf(),
        ..Filed::default()
    };
    let shelf = Shelf {
        owner: String::new(),
        files: vec![file],
        entries: vec![1],
    };
    loaded(&shelf, None, ["program", ""], false)
}

/// Loads the file at `path` as an editor holds it: `source`, saved or
/// not, a program or any other file of its package.
pub fn load_open(path: &Path, source: &str) -> Result<LoadResult> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let entries = vec![(path.to_path_buf(), source.to_string())];
    let shelf = Shelf::around(dir, &entries)?;
    let root = crate::install::find_project_root(dir);
    loaded(&shelf, root.as_deref(), ["part", ""], true)
}

/// The name of the package of the file at `path`, open as `source`, then the
/// files it sees and those of the prelude: in sheets the path of each, its
/// package and its path there, then their texts.
pub fn in_sight(path: &Path, source: &str) -> [String; 5] {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let entries = [(path.to_path_buf(), source.to_string())];
    let around = Shelf::around(dir, &entries).ok();
    let (mut rows, mut texts) = (String::new(), String::new());
    if let Some(shelf) = &around {
        for (nth, file) in shelf.files.iter().enumerate() {
            let is_open = shelf.entries[0] == nth + 1;
            let place = if is_open { path } else { &file.path };
            let place = place.to_string_lossy();
            let row = [&place, &file.origin[..], &file.place];
            rows += &sheets([&sheets(row)[..]]);
            texts += &sheets([&file.text[..]]);
        }
    }
    let row = |file: &BundledFile| sheets([&sheets([file.abs_path, PRELUDE, file.path])[..]]);
    let prelude = prelude::files();
    let owner = around.map(|shelf| shelf.owner);
    [
        owner.unwrap_or_default(),
        rows,
        texts,
        prelude.iter().map(row).collect(),
        sheets(prelude.iter().map(|file| file.written)),
    ]
}

/// What each of the files at `paths`, side by side in the folder `dir`,
/// declares, packed, however the program they are of goes.
pub fn items_of(dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let paths: Vec<PathBuf> = paths.iter().map(|path| real(path)).collect();
    let shelf = Shelf::around(&real(dir), &with_sources(&paths)?)?;
    shelf.asked("read", "")
}

/// Where a program starts in each of these files, by the letters of
/// `Stamped::worlds`: the types of all say what a page of one is.
pub fn worlds_of(dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let items = items_of(dir, paths)?;
    let question = sheets(items.iter().map(String::as_str));
    let worlds = crate::codegen::canonc::said("worlds", question).unwrap_or_default();
    Ok(worlds.lines().map(str::to_string).collect())
}

/// The files at `paths`, each with its text.
fn with_sources(paths: &[PathBuf]) -> Result<Vec<(PathBuf, String)>> {
    let read = |path: &PathBuf| {
        let source = fs::read_to_string(path).map_err(|err| CanonError::CheckError {
            message: format!("could not read `{}`: {}", path.display(), err),
            span: Span::default(),
        })?;
        Ok((path.clone(), source))
    };
    paths.iter().map(read).collect()
}

fn load_entry(entry: &Path, is_tested: bool) -> Result<LoadResult> {
    let canonical = entry.canonicalize().map_err(|err| CanonError::CheckError {
        message: format!("could not resolve `{}`: {}", entry.display(), err),
        span: Span::default(),
    })?;
    let library = canonical.is_dir();
    let entries: Vec<PathBuf> = if library {
        let mut files: Vec<PathBuf> = fs::read_dir(&canonical)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|e| e == "can")
                    && !p.to_string_lossy().ends_with("_test.can")
            })
            .collect();
        files.sort();
        files
    } else {
        vec![canonical.clone()]
    };
    let dir = if library {
        canonical.as_path()
    } else {
        canonical.parent().unwrap_or_else(|| Path::new("."))
    };
    let shelf = Shelf::around(dir, &with_sources(&entries)?)?;
    let families = if is_tested { "String" } else { "" };
    let root = crate::install::find_project_root(dir);
    loaded(&shelf, root.as_deref(), ["program", families], library)
}

fn deps_of(dir: &Path) -> Result<Option<PathBuf>> {
    crate::deps::dir(dir).map_err(|message| CanonError::CheckError {
        message,
        span: Span::default(),
    })
}

/// The WIT a project's bindings import: each source directly under its
/// `wit/` and its dependencies', parsed as `canon install` parses it and
/// merged over the vendored WASI. `None` when the project declares none.
fn project_wit(root: Option<&Path>) -> Result<Option<Resolve>> {
    let Some(root) = root else {
        return Ok(None);
    };
    let entries = crate::install::import_paths(root).map_err(|e| CanonError::CheckError {
        message: e,
        span: Span::default(),
    })?;
    if entries.is_empty() {
        return Ok(None);
    }
    let mut resolve = crate::codegen::vendored_resolve().clone();
    for entry in &entries {
        let wit_error = |err: String| CanonError::CheckError {
            message: format!("`{}`: {err}", entry.display()),
            span: Span::default(),
        };
        let source = crate::bindgen::parse_input(entry).map_err(|e| wit_error(e.to_string()))?;
        resolve
            .merge(source)
            .map_err(|e| wit_error(format!("{e:#}")))?;
    }
    Ok(Some(resolve))
}

/// Whether the file at `path` is one of a package fetched or generated.
pub fn is_packaged(path: &Path) -> bool {
    path.iter().any(|s| s.to_string_lossy().contains('@'))
}

/// The files of the prelude that declare each name, loaded or not.
static OF_PRELUDE: LazyLock<BTreeMap<String, Vec<&BundledFile>>> = LazyLock::new(|| {
    let mut names: BTreeMap<String, Vec<&BundledFile>> = BTreeMap::new();
    for file in bundled_package(PRELUDE).map_or(&[][..], |package| package.files) {
        for name in prelude::told(file).names.split(' ') {
            names.entry(name.to_string()).or_default().push(file);
        }
    }
    names
});

/// Every name the prelude declares — the vocabulary a misspelt reference is
/// measured against.
pub fn prelude_names() -> impl Iterator<Item = &'static str> {
    OF_PRELUDE.keys().map(String::as_str)
}

/// Whether the prelude declares `name` where every file sees it.
pub(crate) fn is_prelude_name(name: &str) -> bool {
    let mut files = OF_PRELUDE.get(name).into_iter().flatten();
    files.any(|file| !file.path.contains('/'))
}

/// Whether the file at `path` is one of the prelude's own, which every
/// program loads from the compiler.
pub fn is_bundled(path: &Path) -> bool {
    bundled_twin(path).is_some()
}

/// The id spans lexed from `path` carry (`error::file_id` over the
/// path as displayed) — the one place a path becomes an id, so the
/// loader and the format phase agree on it.
pub fn file_id_of(path: &Path) -> u32 {
    crate::error::file_id(&path.display().to_string())
}

/// True for a lowercase-kebab package namespace or name segment
/// (matching the OCI / wkg package-name grammar Canon adopts).
pub(crate) fn valid_pkg_seg(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// True for a non-empty semver-ish version string (`1.2.3`,
/// `0.3.3`, …).
pub(crate) fn valid_pkg_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+')
}

/// The WIT files of the project of the file at `path`, each with its text: in
/// its `wit/`, or in a folder there.
pub(crate) fn wits_of(path: &Path) -> String {
    let below = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
    let root = crate::install::find_project_root(path).unwrap_or_default();
    let files = below(root.join("wit")).flat_map(|entry| match entry.path() {
        folder if folder.is_dir() => below(folder).map(|entry| entry.path()).collect(),
        file => vec![file],
    });
    files
        .filter_map(|file| {
            let text = fs::read_to_string(&file).ok()?;
            Some(sheets([&sheets([&file.to_string_lossy()[..], &text])[..]]))
        })
        .collect()
}

/// The id spans lexed from a bundled file carry.
pub(crate) fn bundled_file_id(file: &BundledFile) -> u32 {
    crate::error::file_id(&format!("canon/{}", file.path))
}
