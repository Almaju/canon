use crate::error::{CanonError, Result, Span};
use crate::prelude;
use crate::reading::{sheets, unbound, Filed, Shelf};
use crate::stamped::Stamped;
use crate::written::{self, Declaration, Kind, Laid};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// Every file under `dir` that may declare a name: a folder's files, then
/// its folders from the last. The package's own leave out what is fetched,
/// generated or hidden.
fn shelved(dir: &Path, is_own: bool, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    entries.sort();
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    let is_read = |path: &PathBuf| path.extension().is_some_and(|e| e == "can" || e == "md");
    out.extend(files.into_iter().filter(is_read));
    for folder in folders.into_iter().rev() {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let is_left = name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&&name[..]);
        if !is_own || !(is_left || crate::deps::is_dependency(&name)) {
            shelved(&folder, is_own, out);
        }
    }
}

/// The names a file imports, each with the path it is imported by, as its
/// first lines write them.
pub(crate) fn imports_of(text: &str) -> Vec<(&str, &str)> {
    let lines = text.lines().map_while(|line| line.rsplit_once(" from "));
    let lines = lines.filter(|(names, _)| !names.contains('='));
    lines
        .flat_map(|(names, path)| names.split(" & ").map(move |name| (name, path)))
        .collect()
}

/// The names that a file writes, one that starts a type at least.
fn words_of(text: &str) -> HashSet<&str> {
    let words = text.split(|c: char| !c.is_ascii_alphanumeric());
    let words = words.filter(|word| word.starts_with(|c: char| c.is_ascii_uppercase()));
    words.collect()
}

/// The file `stem` names in the folder `dir`: `<stem>.can`, or a
/// Markdown document `<stem>.md` — referencing the PascalCase name
/// it kebab-cases to (`Notes` → `notes.md`) loads its contents as a
/// `Markdown` value, so markdown lives in `.md`, not in string
/// literals.
fn stem_matches(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let files = ["can", "md"].map(|ext| dir.join(format!("{stem}.{ext}")));
    files.into_iter().filter(|path| path.is_file()).collect()
}

/// The files beside a loose program at `path` that it names, and those that
/// they do, in its folder or in one they import from.
fn named_from(path: &Path, text: &str) -> Vec<PathBuf> {
    let mut near = Vec::new();
    let mut queue = vec![(path.to_path_buf(), text.to_string())];
    let root = path.parent().unwrap_or(Path::new("")).to_path_buf();
    while let Some((path, text)) = queue.pop() {
        let dir = path.parent().unwrap_or(Path::new(""));
        let folders = imports_of(&text).into_iter();
        let folders = folders.map(|(_, path)| root.join(path.replace('.', "/")));
        let mut folders: BTreeSet<PathBuf> = folders.collect();
        folders.insert(dir.to_path_buf());
        let words = words_of(&text);
        for folder in folders {
            let mut found: Vec<PathBuf> = { words.iter() }
                .flat_map(|name| stem_matches(&folder, &kebab_case(name)))
                .collect();
            found.sort();
            for found in found {
                if found != path && !near.contains(&found) {
                    near.push(found.clone());
                    let text = fs::read_to_string(&found).unwrap_or_default();
                    queue.push((found, text));
                }
            }
        }
    }
    near.sort();
    near
}

impl Shelf {
    /// The files that the program made of `entries`, in the folder `dir`,
    /// may name, and how `canonc` calls each entry.
    fn around(dir: &Path, entries: &[(PathBuf, String)]) -> Result<(Shelf, Vec<String>)> {
        let project = find_project_root(dir);
        let src = project.as_ref().map(|root| root.join("src"));
        let src = src.filter(|src| dir.starts_with(src));
        let root = src.as_deref().unwrap_or(dir);
        let mut paths = Vec::new();
        match &src {
            Some(src) => shelved(src, true, &mut paths),
            // Programs side by side in a folder see the files they name only.
            None => {
                for (path, text) in entries {
                    paths.push(path.clone());
                    paths.extend(named_from(path, text));
                }
            }
        }
        let bindgen = project.as_ref().map(|root| root.join("bindgen"));
        let view = deps_of(dir)?.and_then(|view| view.canonicalize().ok());
        let mut files: Vec<Filed> = Vec::new();
        let mut berths = vec![String::new(); entries.len()];
        let mut seen = HashSet::new();
        let mut add = |at: &Path, origin: &str, place: String, urn| -> Result<()> {
            let path = at.canonicalize().unwrap_or_else(|_| at.to_path_buf());
            if !seen.insert(path.clone()) {
                return Ok(());
            }
            let entry = entries.iter().position(|(entry, _)| *entry == path);
            let (origin, place) = match (bundled_twin(&path), entry) {
                (Some((pkg, file)), Some(_)) => (pkg.name.to_string(), file.path.to_string()),
                (Some(_), None) => return Ok(()),
                (None, _) => (origin.to_string(), place),
            };
            let text = match entry {
                Some(entry) => entries[entry].1.clone(),
                None => fs::read_to_string(&path).map_err(|err| CanonError::CheckError {
                    message: format!("could not read `{}`: {}", path.display(), err),
                    span: Span::default(),
                })?,
            };
            let file = Filed {
                origin,
                place,
                file: file_id_of(&path),
                text: text.into(),
                path,
                urn,
            };
            if let Some(entry) = entry {
                berths[entry] = file.berth();
            }
            files.push(file);
            Ok(())
        };
        let within = |path: &Path, root: &Path| -> String {
            let place = path.strip_prefix(root).unwrap_or(path);
            place.to_string_lossy().replace('\\', "/")
        };
        for (path, _) in entries.iter().filter(|(path, _)| !paths.contains(path)) {
            add(path, "", within(path, root), None)?;
        }
        for path in &paths {
            add(path, "", within(path, root), None)?;
        }
        if let Some(bindgen) = &bindgen {
            let mut paths = Vec::new();
            shelved(bindgen, false, &mut paths);
            for path in paths {
                let place = within(&path, bindgen);
                let urn = vendored_urn(&path, bindgen)?;
                add(&path, "", format!("bindgen/{place}"), urn)?;
            }
        }
        if let Some(view) = &view {
            let mut paths = Vec::new();
            shelved(view, false, &mut paths);
            for path in paths {
                let place = within(&path, view);
                let urn = vendored_urn(&path, view)?;
                let mut parts = place.splitn(3, '/').skip(1);
                let origin = parts.next().unwrap_or_default();
                let origin = origin.split('@').next().unwrap_or_default();
                let place = parts.next().unwrap_or_default();
                add(&path, origin, place.to_string(), urn)?;
            }
        }
        let owner = local_package_name(project.as_deref().unwrap_or(dir));
        Ok((Shelf { owner, files }, berths))
    }

    /// Where `file` imports the module `path` from: the package, and the
    /// module in it.
    fn module(&self, file: &Filed, path: &str) -> [(String, String); 2] {
        let owner = match &file.origin[..] {
            "" => &self.owner[..],
            origin => origin,
        };
        let own = if path == owner { "" } else { path };
        let (package, module) = path.split_once('.').unwrap_or((path, ""));
        [
            (file.origin.clone(), own.to_string()),
            (package.to_string(), module.to_string()),
        ]
    }

    /// The files that each one names, by their ranks.
    pub fn links(&self) -> Vec<String> {
        let mut by_name: HashMap<(&str, String, &str), usize> = HashMap::new();
        for (nth, file) in self.files.iter().enumerate() {
            let name = file.name();
            let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
            by_name
                .entry((&file.origin, file.module(), stem))
                .or_insert(nth + 1);
        }
        let of = |file: &Filed| {
            let paths: BTreeSet<&str> = imports_of(&file.text).iter().map(|i| i.1).collect();
            let mut modules = vec![(file.origin.clone(), file.module())];
            modules.extend(paths.into_iter().flat_map(|path| self.module(file, path)));
            let mut links = BTreeSet::new();
            for word in words_of(&file.text) {
                let stem = kebab_case(word);
                let found = modules.iter().filter_map(|(origin, module)| {
                    by_name.get(&(&origin[..], module.clone(), &stem[..]))
                });
                links.extend(found.copied());
            }
            let links: Vec<String> = links.iter().map(|rank| rank.to_string()).collect();
            links.join(" ")
        };
        self.files.iter().map(of).collect()
    }
}

impl Filed {
    fn name(&self) -> &str {
        self.place
            .rsplit_once('/')
            .map_or(&self.place, |(_, name)| name)
    }

    pub fn module(&self) -> String {
        module_of(&self.place)
    }
}

/// The folders from the root of its package to the file at `place`, versions
/// dropped.
fn module_of(place: &str) -> String {
    let folders = place.rsplit_once('/').map_or("", |(folders, _)| folders);
    let folders = folders
        .strip_prefix("bindgen/")
        .unwrap_or(folders)
        .split('/');
    let folders = folders.map(|f| f.split('@').next().unwrap_or(f));
    folders.collect::<Vec<_>>().join(".")
}

/// Walk up from `start` looking for the nearest project root — a
/// directory carrying one of the structural markers: a `src/` tree of
/// `.can` files, or a `wit/` or `bindgen/` tree (see
/// `install::is_project_root`; there is no manifest file). Returns
/// that directory, or `None` if the walk reaches the filesystem root
/// without finding one. Used to anchor the `bindgen/` lookup so a
/// project's installed bindings are reachable from any source file
/// beneath the project root.
fn find_project_root(start: &Path) -> Option<PathBuf> {
    crate::install::find_project_root(start)
}

/// The local package's name: its directory's, as a qualifier spells it.
fn local_package_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The program that `entries` start in `shelf`, whose bindings import the
/// `wit/` of the project `root`: its errors where the source has them.
fn loaded(
    shelf: &Shelf,
    entries: &[String],
    root: Option<&Path>,
    [mode, families]: [&str; 2],
    library: bool,
) -> Result<LoadResult> {
    let parts = shelf.asked(entries, mode, families)?;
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
        origin: String::new(),
        place: path.display().to_string(),
        file: file_id_of(path),
        text: source.into(),
        path: path.to_path_buf(),
        urn: None,
    };
    let entries = vec![file.berth()];
    let shelf = Shelf {
        owner: String::new(),
        files: vec![file],
    };
    loaded(&shelf, &entries, None, ["program", ""], false)
}

/// Loads the file at `path` as an editor holds it: `source`, saved or
/// not, a program or any other file of its package.
pub fn load_open(path: &Path, source: &str) -> Result<LoadResult> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let entries = vec![(path.to_path_buf(), source.to_string())];
    let (shelf, entries) = Shelf::around(dir, &entries)?;
    let root = find_project_root(dir);
    loaded(&shelf, &entries, root.as_deref(), ["part", ""], true)
}

/// What the file at `path`, open as `source`, may name, each declaration
/// with its file: its own, those of its folder, of the modules it imports
/// from, and the prelude's. A declaration that does not read yet is left
/// out, and so is what does not resolve: a file being written loses
/// nothing else to it.
pub fn in_sight(path: &Path, source: &str) -> Vec<(PathBuf, Declaration)> {
    static PRELUDES: LazyLock<Vec<Vec<Declaration>>> = LazyLock::new(|| {
        let files = bundled_package(PRELUDE).map_or(&[][..], |p| p.files);
        let texts: Vec<_> = files.iter().map(|f| (f.written, 0)).collect();
        let read = written::declarations(&texts).into_iter();
        read.map(|(all, _)| all).collect()
    });
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let prelude = || {
        let files = bundled_package(PRELUDE).into_iter().flat_map(|p| p.files);
        files.zip(&*PRELUDES)
    };
    let imports = imports_of(source);
    let entries = [(path.to_path_buf(), source.to_string())];
    let shelf = Shelf::around(dir, &entries).ok();
    // The files of its folder, whole, then those it imports from.
    let mut near: Vec<(&Path, &str, Option<Vec<&str>>)> = vec![(path, source, None)];
    let mut out: Vec<(PathBuf, Declaration)> = Vec::new();
    let is_of = |item: &Declaration, names: &[&str]| {
        let is_it = |name: &str| names.contains(&name);
        item.defines().is_some_and(is_it) || is_it(&item.answer)
    };
    if let Some((shelf, own)) = { shelf.as_ref() }.and_then(|(shelf, berths)| {
        Some((
            shelf,
            shelf.files.iter().find(|file| file.berth() == berths[0])?,
        ))
    }) {
        near.extend(shelf.files.iter().filter_map(|filed| {
            let is_beside = filed.origin == own.origin && filed.module() == own.module();
            let is_near = is_beside && filed.path != path && !filed.name().ends_with("_test.can");
            is_near.then_some((filed.path.as_path(), &*filed.text, None))
        }));
        let paths: BTreeSet<&str> = imports.iter().map(|(_, path)| *path).collect();
        for from in paths {
            let names = imports.iter().filter(|(_, path)| *path == from);
            let names: Vec<&str> = names.map(|(name, _)| *name).collect();
            let places = shelf.module(own, from);
            let is_it = |origin: &str, module: String| {
                let mut places = places.iter();
                places.any(|place| place.0 == origin && place.1 == module)
            };
            let of_shelf = { shelf.files.iter() }
                .filter(|filed| is_it(&filed.origin, filed.module()))
                .map(|filed| (filed.path.as_path(), &*filed.text, Some(names.clone())));
            near.extend(of_shelf);
            let of_prelude = prelude().filter(|(file, _)| is_it(PRELUDE, module_of(file.path)));
            for (file, items) in of_prelude {
                let items = items.iter().filter(|item| is_of(item, &names));
                out.extend(items.map(|item| (PathBuf::from(file.abs_path), item.clone())));
            }
        }
    }
    let texts: Vec<(&str, u32)> = near.iter().map(|(_, text, _)| (*text, 0)).collect();
    let near = near.iter().zip(written::declarations(&texts));
    out.extend(near.flat_map(|((path, _, names), (items, _))| {
        let items = items.into_iter();
        let items = items.filter(|item| names.as_ref().is_none_or(|names| is_of(item, names)));
        items.map(|item| (path.to_path_buf(), item))
    }));
    // A type of the package takes the place of the prelude's.
    let own = out.iter().filter_map(|(_, item)| item.defines());
    let own: HashSet<String> = own.map(str::to_string).collect();
    for (file, items) in prelude().filter(|(file, _)| Path::new(file.abs_path) != path) {
        // Of the host, a program names the capabilities.
        let of_host = urn_base_for_bundled_path(file.path).is_some();
        let items = items.iter().filter(|item| match item.kind {
            Kind::Type => {
                let name = item.defines().unwrap_or_default();
                let named = || names_interface(name, bundled_file_id(file));
                !own.contains(name) && (!of_host || named())
            }
            Kind::Passage => !of_host && !own.contains(&item.answer),
            Kind::Example => false,
        });
        out.extend(items.map(|item| (PathBuf::from(file.abs_path), item.clone())));
    }
    out
}

/// Whether the type `name` of `file` is the capability of the interface that
/// the binding file is of.
fn names_interface(name: &str, file: u32) -> bool {
    let name = match name {
        "Clock" => "SystemClock",
        "Disk" => "Preopens",
        "Errors" => "Stderr",
        "Input" => "Stdin",
        "Network" => "IpNameLookup",
        "Output" => "Stdout",
        _ => name,
    };
    let path = crate::error::file_path(file).unwrap_or_default();
    let path = path.replace('\\', "/");
    let module = path.strip_suffix("/main.can").unwrap_or_default();
    let folder = module.rsplit('/').next().unwrap_or_default();
    path.contains('@') && folder.replace('-', "") == name.to_lowercase()
}

/// What each of the files at `paths`, side by side in the folder `dir`,
/// declares, packed, however the program they are of goes.
pub fn items_of(dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let paths: Vec<PathBuf> = paths.iter().map(|path| real(path)).collect();
    let (shelf, entries) = Shelf::around(&real(dir), &with_sources(&paths)?)?;
    shelf.asked(&entries, "read", "")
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
    let (shelf, entries) = Shelf::around(dir, &with_sources(&entries)?)?;
    let families = if is_tested { "String" } else { "" };
    let root = find_project_root(dir);
    loaded(
        &shelf,
        &entries,
        root.as_deref(),
        ["program", families],
        library,
    )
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
        message: e.0,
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

const SKIPPED_DIR_NAMES: &[&str] = &["bindgen", "target"];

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

/// The WIT interface that the file at `path`, vendored or generated under
/// `root`, binds, its path spelling it: `<iface>/main.can` in a versioned
/// package directory. A malformed layout is an error here, with nothing left
/// for file contents to get wrong.
fn vendored_urn(path: &Path, root: &Path) -> Result<Option<String>> {
    let Ok(rel) = path.strip_prefix(root) else {
        return Ok(None);
    };
    let root_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "deps".to_string());
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let label = format!("{root_label}/{rel_str}");
    let components: Vec<&str> = rel_str.split('/').collect();
    if components.len() < 3 {
        // `deps/foo.can` or `deps/acme/foo.can` — no package directory
        // to belong to, so no identity can be derived.
        return Err(CanonError::CheckError {
            message: format!(
                "vendored file `{label}` must live under `{root_label}/<namespace>/<name>@<version>/`"
            ),
            span: Span::default(),
        });
    }
    let (ns, dir) = (components[0], components[1]);
    let Some((name, version)) = dir.split_once('@') else {
        return Err(CanonError::CheckError {
            message: format!(
                "vendored package directory `{root_label}/{ns}/{dir}/` is missing its version (expected `{root_label}/{ns}/{dir}@<version>/`)",
            ),
            span: Span::default(),
        });
    };
    if !valid_pkg_seg(ns) || !valid_pkg_seg(name) || !valid_pkg_version(version) {
        return Err(CanonError::CheckError {
            message: format!(
                "malformed vendored package directory `{root_label}/{ns}/{dir}/` (expected `{root_label}/<namespace>/<name>@<version>/` with a lowercase kebab name and a semver-ish version)",
            ),
            span: Span::default(),
        });
    }
    // A dependency's own bindings sit under its `bindgen/`, laid out as
    // a project's are.
    Ok(match &components[2..] {
        ["bindgen", binding @ ..] => urn_base_for_bundled_path(&binding.join("/")),
        _ => interface_of(&components).map(|iface| format!("{ns}:{name}/{iface}@{version}")),
    })
}

/// Derive the binding-base URN a *bundled* file's package-relative path
/// spells, when it has the versioned shape
/// `<ns>/<name>@<version>/<iface>/main.can`. Lenient counterpart of
/// [`vendored_urn`]: the bundled tree ships with the compiler,
/// so a non-versioned path is simply an ordinary source file, never an
/// error.
pub(crate) fn urn_base_for_bundled_path(rel: &str) -> Option<String> {
    let components: Vec<&str> = rel.split('/').collect();
    let iface = interface_of(&components)?;
    let (ns, dir) = (components[0], components[1]);
    let (name, version) = dir.split_once('@')?;
    if !valid_pkg_seg(ns) || !valid_pkg_seg(name) || !valid_pkg_version(version) {
        return None;
    }
    Some(format!("{ns}:{name}/{iface}@{version}"))
}

/// The WIT that the binding file at `path` comes from, with its text: in the
/// `wit/` of its project, a folder of several or a file of its own.
pub(crate) fn wit_of(path: &Path) -> Option<(PathBuf, String)> {
    let root = find_project_root(path)?;
    let place = path.strip_prefix(root.join("bindgen")).ok()?;
    let urn = urn_base_for_bundled_path(&place.to_string_lossy().replace('\\', "/"))?;
    let (package, _) = urn.split_once('/')?;
    let (_, name) = package.split_once(':')?;
    let entries = std::fs::read_dir(root.join("wit")).ok()?.flatten();
    let files = entries.map(|entry| match entry.path() {
        dir if dir.is_dir() => dir.join(format!("{name}.wit")),
        file => file,
    });
    let texts = files.filter_map(|file| Some((std::fs::read_to_string(&file).ok()?, file)));
    let is_of = |line: &str| {
        let rest = line.trim().strip_prefix("package ");
        let rest = rest.and_then(|rest| rest.trim().strip_prefix(package));
        rest.is_some_and(|rest| matches!(rest.chars().next(), None | Some('@' | ';' | ' ')))
    };
    let mut texts = texts.map(|(text, file)| (file, text));
    texts.find(|(_, text)| text.lines().any(is_of))
}

/// The WIT interface a versioned package path's file binds: each
/// interface is a module, `<ns>/<name>@<version>/<iface>/main.can`.
fn interface_of<'a>(components: &[&'a str]) -> Option<&'a str> {
    match components {
        [_, _, iface, "main.can"] if valid_pkg_seg(iface) => Some(iface),
        _ => None,
    }
}

/// The id spans lexed from a bundled file carry.
pub(crate) fn bundled_file_id(file: &BundledFile) -> u32 {
    crate::error::file_id(&format!("canon/{}", file.path))
}

// ---------------------------------------------------------------------------
// Naming
// ---------------------------------------------------------------------------

/// Convert a PascalCase type name to its kebab-case file stem.
/// `UserRole` → `user-role`, `HttpServer` → `http-server`, `Color` → `color`
pub fn kebab_case(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() && i > 0 && chars[i - 1].is_ascii_lowercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}
