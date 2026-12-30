//! `canon install` — materialize external bindings from the project's
//! `wit/` directory and its dependencies'.
//!
//! External imports are declared by file structure, not by a manifest:
//! every immediate entry of `<project>/wit/` is one import source —
//! a directory of cross-referencing `.wit` files (the shape the real
//! WASI vendor tree uses), a single `.wit` file, or a `.wasm` component
//! (deferred until the composition pipeline lands). Putting a WIT
//! source under `wit/` *is* the import declaration; there is nothing
//! else to write. A dependency carries its own `wit/`
//! (`<name>@<version>/wit/`), installed the same way into its own
//! `bindgen/`.
//!
//! For each WIT source this generates one Canon file per interface,
//! writing them under the project's `bindgen/` directory at
//! `<namespace>/<package>@<version>/<iface>/main.can`. The output is the
//! same Canon source `canon bindgen` produces, only relocated:
//! `canon bindgen` was designed for one-shot point-at-a-WIT generation;
//! `canon install` is the flow a user will actually run from inside a
//! project.
//!
//! `bindgen/` is the conventional output directory; it's expected to be
//! gitignored in user projects (the binding files are derivable from
//! the WIT sources under `wit/`, same way `target/` is derivable from
//! Cargo manifests). Compiler-internal packages may commit their
//! `bindgen/` so `cargo build` works on a fresh clone.

use std::fs;
use std::path::{Path, PathBuf};

use crate::bindgen::{self, Written};

/// Enumerate the import sources under `wit_root`: every immediate
/// entry, alphabetically. Hidden entries (dotfiles) are skipped;
/// anything that is neither a directory, a `.wit` file, nor a `.wasm`
/// component is an error — the `wit/` directory is a declaration, so
/// stray files in it are a mistake worth naming.
fn wit_sources(wit_root: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(wit_root)
        .map_err(|e| format!("could not read `{}`: {e}", wit_root.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    let mut sources = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() || name.ends_with(".wit") || name.ends_with(".wasm") {
            sources.push(path);
        } else {
            return Err(format!(
                "unexpected entry `{}` under `{}` (expected a `.wit` file, a directory of `.wit` files, or a `.wasm` component)",
                name,
                wit_root.display()
            ));
        }
    }
    Ok(sources)
}

/// The package roots of a project that import WIT: the project itself,
/// then each dependency (`<name>@<version>`), the ones with a `wit/`. Each materializes its own `bindgen/`, so a
/// dependency's bindings are spelled in it as in its own repository.
fn wit_packages(project_root: &Path) -> Vec<PathBuf> {
    let mut roots = packages(project_root);
    roots.retain(|r| r.join("wit").is_dir());
    roots
}

/// The project itself, then each dependency, as [`crate::deps::dir`]
/// lays them out (`<ns>/<name>@<version>/`).
fn packages(project_root: &Path) -> Vec<PathBuf> {
    let deps_dir = crate::deps::dir(project_root).ok().flatten();
    let mut deps: Vec<PathBuf> = deps_dir
        .into_iter()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten())
        .flat_map(|ns| fs::read_dir(ns.path()).into_iter().flatten().flatten())
        .map(|pkg| pkg.path())
        .collect();
    deps.sort();
    let mut roots = vec![project_root.to_path_buf()];
    roots.extend(deps);
    roots
}

/// Every component the project and its dependencies ship under
/// `components/`: what `compose::plug` links into the program.
pub fn components(project_root: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = packages(project_root)
        .iter()
        .flat_map(|p| {
            fs::read_dir(p.join("components"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "wasm"))
        .collect();
    found.sort();
    found
}

/// The path of every import source of the project rooted at
/// `project_root`, its own `wit/` first, then its dependencies': what
/// its bindings import.
pub fn import_paths(project_root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    for package in wit_packages(project_root) {
        paths.extend(wit_sources(&package.join("wit"))?);
    }
    Ok(paths)
}

/// Writes the bindings of every import source of the project, its own and
/// each dependency's, into the `bindgen/` of its package, where they are not
/// there yet. `canon run`, `check`, `build` and `test` do it first, so users
/// don't have to remember a separate step.
pub fn install(project_root: &Path) -> Result<Written, String> {
    let mut written = Written::default();
    for package in wit_packages(project_root) {
        for source in wit_sources(&package.join("wit"))? {
            if source.extension().is_some_and(|e| e == "wasm") {
                written.skipped.push(format!(
                    "import `{}`: bundled wasm components are not yet supported by `canon install`",
                    source.display()
                ));
                continue;
            }
            let made = bindgen::write(&source, &package.join("bindgen"))
                .map_err(|e| format!("bindgen failed for `{}`: {e}", source.display()))?;
            if made.files.is_empty() && made.skipped.is_empty() {
                return Err(format!("`{}` produced no interfaces", source.display()));
            }
            written.files.extend(made.files);
            written.skipped.extend(made.skipped);
            written.changed += made.changed;
        }
    }
    written.files.sort();
    Ok(written)
}

/// Walk up from `start` looking for the nearest project root — a
/// directory carrying any of the structural project markers: a `src/`
/// tree of `.can` sources, or a `wit/` or `bindgen/` tree. Returns `None` if the walk reaches the filesystem root
/// without finding one. `start` may be a file or a directory.
pub fn find_project_root(start: &Path) -> Option<PathBuf> {
    let mut cur: PathBuf = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };
    loop {
        if is_project_root(&cur) {
            return Some(cur);
        }
        cur = cur.parent()?.to_path_buf();
    }
}

/// The structural project-root test: a directory is a project root when
/// it holds a `src/` tree of `.can` sources or any of the conventional
/// project trees (`wit/`, `bindgen/`). Structure is the only
/// marker — no manifest file, and no reserved filename: which `src/`
/// file is the entry point is a question of *shape* (the world-shaped
/// declaration it contains), answered where targets are resolved.
pub fn is_project_root(dir: &Path) -> bool {
    has_can_file(&dir.join("src")) || dir.join("wit").is_dir() || dir.join("bindgen").is_dir()
}

/// Whether `dir` directly contains a `.can` file. The `src/`-marker
/// test above and package/workspace discovery in the CLI share it.
pub fn has_can_file(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                let p = e.path();
                p.is_file() && p.extension().is_some_and(|ext| ext == "can")
            })
        })
        .unwrap_or(false)
}
