use crate::checker::BUILTIN_TYPES;
use crate::prelude;
use crate::reading::sheets;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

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
    /// The package's `wit/` files, vendored beside its
    /// sources by `canon add`; paths relative to the package root.
    pub assets: &'static [BundledAsset],
}

/// A non-source file of a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledAsset {
    /// Path relative to the package root, e.g. `"wit/sandbox.wit"`.
    pub path: &'static str,
    pub written: &'static str,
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
pub(crate) fn bundled_twin(path: &Path) -> Option<(&'static BundledPackage, &'static BundledFile)> {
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

/// The names that every file sees: a case of a WIT that has one of them needs
/// a declaration.
pub fn staples() -> String {
    let is_seen = |files: &Vec<&BundledFile>| files.iter().any(|file| !file.path.contains('/'));
    let names = OF_PRELUDE.iter().filter(|(_, files)| is_seen(files));
    let names = names.map(|(name, _)| name.as_str());
    let names: Vec<&str> = BUILTIN_TYPES.iter().copied().chain(names).collect();
    format!(" {} ", names.join(" "))
}

/// Whether the file at `path` is one of the prelude's own, which every
/// program loads from the compiler.
pub fn is_bundled(path: &Path) -> bool {
    bundled_twin(path).is_some()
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
