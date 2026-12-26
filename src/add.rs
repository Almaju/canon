//! `canon add` — put a dependency in the project's `src/`.
//!
//! A dependency is an entry of `src/` named `<name>@<version>`, the name
//! being the pin (see [`crate::deps`]). There is nothing else to write —
//! no manifest, no lockfile — and the argument's shape says what the
//! entry is: a bare `<ns>/<name>` is a package that ships in the compiler
//! binary beside the prelude, copied as a directory at the toolchain's
//! version; `<git-url>@<tag>` is a repository whose last two path
//! segments name the package, written as a pin — a file holding the URL —
//! once the tag is fetched. A repository holding several packages names
//! one by its folder after `//` (`<git-url>//<folder>@<tag>`), pinned by
//! the repository's tag `<folder>@<tag>`. Adding a package already there
//! at another version replaces it: a project holds one version of a
//! package.

use std::fs;
use std::path::{Path, PathBuf};

use crate::loader::{BundledPackage, BUNDLED_PACKAGES, PRELUDE};

/// The version every bundled package carries — the toolchain's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Outcome of a successful add.
#[derive(Debug)]
pub struct AddOutcome {
    /// `<ns>/<name>` of what was vendored.
    pub package: String,
    pub version: String,
    /// The dependency's entry, `src/<name>@<version>`.
    pub dir: PathBuf,
    /// Number of source files written into it.
    pub files: usize,
    /// The version this add replaced, when one was vendored already.
    pub replaced: Option<String>,
}

/// The bundled packages `canon add` can vendor: everything but the
/// prelude, which every program already has.
pub fn addable() -> impl Iterator<Item = &'static BundledPackage> {
    BUNDLED_PACKAGES.iter().filter(|p| p.name != PRELUDE)
}

/// Add `spec` — a bundled package name or `<git-url>@<tag>` — under
/// `<project_root>/src/`.
pub fn add(project_root: &Path, spec: &str) -> Result<AddOutcome, String> {
    match spec.rsplit_once('@') {
        Some((url, tag)) if !url.is_empty() && !tag.is_empty() => add_git(project_root, url, tag),
        _ => add_bundled(project_root, spec),
    }
}

/// Every package of canon-packages: its name, its version and the
/// names its root module declares (`just package-index`).
const CANON_PACKAGES: &str = include_str!("canon_packages.txt");

fn canon_packages() -> impl Iterator<Item = (&'static str, &'static str, Vec<&'static str>)> {
    CANON_PACKAGES.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        Some((words.next()?, words.next()?, words.collect()))
    })
}

/// The command that adds a package of canon-packages, at its version.
pub fn moved_add(leaf: &str) -> String {
    let version = canon_packages()
        .find(|(name, _, _)| *name == leaf)
        .map_or("0.1.0", |(_, version, _)| version);
    format!("canon add https://github.com/Almaju/canon-packages//{leaf}@v{version}")
}

/// The packages of canon-packages whose root module declares `name`.
pub fn declaring_packages(name: &str) -> Vec<&'static str> {
    canon_packages()
        .filter(|(_, _, names)| names.contains(&name))
        .map(|(package, _, _)| package)
        .collect()
}

fn add_bundled(project_root: &Path, name: &str) -> Result<AddOutcome, String> {
    if let Some(leaf) = name
        .strip_prefix("canon/")
        .filter(|l| canon_packages().any(|(package, _, _)| package == *l))
    {
        return Err(format!(
            "`{name}` does not ship with the toolchain; it lives in canon-packages: `{}` (every version: https://almaju.github.io/canon-packages/#{leaf})",
            moved_add(leaf)
        ));
    }
    if name == PRELUDE {
        return Err(format!(
            "`{PRELUDE}` is the prelude — every program already has it"
        ));
    }
    let Some(pkg) = addable().find(|p| p.name == name) else {
        let known: Vec<&str> = addable().map(|p| p.name).collect();
        return Err(format!(
            "no bundled package named `{name}` (this toolchain ships: {}); a git package is `<git-url>@<tag>`",
            known.join(", ")
        ));
    };
    let Some((ns, leaf)) = name.split_once('/').filter(|(_, l)| !l.contains('/')) else {
        return Err(format!(
            "`{name}` has no `<namespace>/<name>` shape a dependency can spell"
        ));
    };
    let sources: Vec<(String, Vec<u8>)> = pkg
        .files
        .iter()
        .map(|f| (f.path.to_string(), f.written.as_bytes().to_vec()))
        .chain(
            pkg.assets
                .iter()
                .map(|a| (a.path.to_string(), a.bytes.to_vec())),
        )
        .collect();
    vendor(project_root, ns, leaf, VERSION, &sources)
}

/// Pin `url` at `tag`: write `src/<name>@<version>`, a file whose one
/// line is `url`, once the tag is fetched into the store. The tag is the
/// version (a leading `v` dropped).
fn add_git(project_root: &Path, url: &str, tag: &str) -> Result<AddOutcome, String> {
    let version = tag.trim_start_matches('v');
    let (ns, name) = crate::deps::named(url)?;
    crate::deps::fetch(url, version)?;
    let replaced = remove_other_versions(project_root, &name, version)?;
    let pin = project_root.join("src").join(format!("{name}@{version}"));
    fs::create_dir_all(project_root.join("src"))
        .map_err(|e| format!("could not create `{}`: {e}", pin.display()))?;
    fs::write(&pin, format!("{url}\n"))
        .map_err(|e| format!("could not write `{}`: {e}", pin.display()))?;
    Ok(AddOutcome {
        package: format!("{ns}/{name}"),
        version: version.to_string(),
        dir: pin,
        files: 1,
        replaced,
    })
}

/// Remove every copy or pin of `name` in `src/`, returning its version
/// when it differs from `version`.
fn remove_other_versions(
    project_root: &Path,
    name: &str,
    version: &str,
) -> Result<Option<String>, String> {
    let mut replaced = None;
    for entry in fs::read_dir(project_root.join("src"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file_name = entry.file_name();
        let Some((existing, old)) = file_name.to_str().and_then(|n| n.split_once('@')) else {
            continue;
        };
        if existing != name {
            continue;
        }
        if old != version {
            replaced = Some(old.to_string());
        }
        let path = entry.path();
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        removed.map_err(|e| format!("could not remove `{}`: {e}", path.display()))?;
    }
    Ok(replaced)
}

/// Write `sources` to `src/<name>@<version>/`, removing any other version
/// of the package first.
fn vendor(
    project_root: &Path,
    ns: &str,
    name: &str,
    version: &str,
    sources: &[(String, Vec<u8>)],
) -> Result<AddOutcome, String> {
    let dir = project_root.join("src").join(format!("{name}@{version}"));
    let replaced = remove_other_versions(project_root, name, version)?;
    for (rel, source) in sources {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("could not create `{}`: {e}", parent.display()))?;
        }
        fs::write(&target, source)
            .map_err(|e| format!("could not write `{}`: {e}", target.display()))?;
    }
    Ok(AddOutcome {
        package: format!("{ns}/{name}"),
        version: version.to_string(),
        dir,
        files: sources.len(),
        replaced,
    })
}
