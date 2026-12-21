//! A package's dependencies, as the loader sees them.
//!
//! A dependency is an entry of the package's `src/` whose name carries a
//! version, `<name>@<version>`: a directory holding the other package's
//! sources in place, or a pin — a file whose one line is the git
//! repository the package comes from (`<git-url>`, or
//! `<git-url>//<folder>` for a folder of one), fetched at the tag
//! `v<version>` (`<folder>@v<version>`). Either way the package is
//! imported by its name (`Octets <- crypto`). A fetched package lands
//! once in the store, `$CANON_INSTALL/deps/` (`~/.canon/deps/`), and the
//! entries of its own `src/` are followed the same way, so a pin is all a
//! package commits. The loader reads every package a project reaches
//! from a view, `$CANON_INSTALL/views/<sources>/<ns>/<name>@<version>/`,
//! rebuilt when what it reaches changes; the namespace is the
//! repository's owner (`local` for a directory).

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// Whether a `src/` entry named `name` is a dependency rather than a
/// module of the package itself.
pub fn is_dependency(name: &str) -> bool {
    name.contains('@')
}

fn is_dependency_path(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| is_dependency(&n.to_string_lossy()))
}

/// The view of every package the sources at `root` reach — a package's
/// `src/`, or a directory of loose files — laid out
/// `<ns>/<name>@<version>/`; `None` when they have no dependency. A root
/// holding a `src/` is read through it.
pub fn dir(root: &Path) -> Result<Option<PathBuf>, String> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let src = root.join("src");
    let root = if src.is_dir() { src } else { root };
    let own = entries(&root)?;
    if own.is_empty() {
        return Ok(None);
    }
    let mut reached = BTreeMap::new();
    reach(own, &mut reached)?;
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    let view = home()?
        .join("views")
        .join(format!("{:016x}", hasher.finish()));
    let stamp: String = reached
        .values()
        .map(|p| format!("{} {}\n", p.dir.display(), newest(&p.dir)))
        .collect();
    if fs::read_to_string(view.join(".stamp")).is_ok_and(|s| s == stamp) {
        return Ok(Some(view));
    }
    // Built aside and moved into place, so a concurrent `canon` reads a
    // whole view, the old one or the new.
    let unique = unique();
    let fresh = view.with_extension(format!("new-{unique}"));
    let _ = fs::remove_dir_all(&fresh);
    for (name, pkg) in &reached {
        let target = fresh.join(&pkg.ns).join(format!("{name}@{}", pkg.version));
        copy_filtered(&pkg.dir, &target, &|p| {
            p.parent() != Some(pkg.dir.as_path()) || !is_dependency_path(p)
        })?;
    }
    fs::create_dir_all(&fresh)
        .map_err(|e| format!("could not create `{}`: {e}", fresh.display()))?;
    fs::write(fresh.join(".stamp"), stamp)
        .map_err(|e| format!("could not write `{}`: {e}", fresh.display()))?;
    let stale = view.with_extension(format!("old-{unique}"));
    let _ = fs::rename(&view, &stale);
    let _ = fs::remove_dir_all(&stale);
    if fs::rename(&fresh, &view).is_err() {
        let _ = fs::remove_dir_all(&fresh);
    }
    Ok(Some(view))
}

/// The namespace and name a pin's source gives its package: the
/// repository's owner, and its last path segment or the `//<folder>`'s.
pub fn named(source: &str) -> Result<(String, String), String> {
    let (repo, folder) = split(source);
    let mut segments = repo
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .filter(|s| !s.is_empty());
    let (Some(name), Some(ns)) = (segments.next(), segments.next()) else {
        return Err(format!(
            "`{repo}` names no `<owner>/<name>` — the last two path segments are the package's"
        ));
    };
    let name = folder.map_or(name, |f| f.rsplit('/').next().unwrap_or(f));
    Ok((ns.to_lowercase(), name.to_lowercase()))
}

/// Fetch the package `source` names at `version` into the store, unless
/// it is there already. Returns its store directory: the package laid
/// out as the loader reads it, its own dependencies among its entries.
pub fn fetch(source: &str, version: &str) -> Result<PathBuf, String> {
    let (ns, name) = named(source)?;
    let store = home()?
        .join("deps")
        .join(&ns)
        .join(format!("{name}@{version}"));
    if store.is_dir() {
        return Ok(store);
    }
    let (url, folder) = split(source);
    let tag = |t: String| folder.map_or(t.clone(), |f| format!("{f}@{t}"));
    let unique = unique();
    let clone = env::temp_dir().join(format!("canon-fetch-{unique}-{ns}-{name}"));
    let _ = fs::remove_dir_all(&clone);
    let mut refused = String::new();
    for candidate in [tag(format!("v{version}")), tag(version.to_string())] {
        let cloned = Command::new("git")
            // The sources as committed: a checkout that turns LF into
            // CRLF (`core.autocrlf`, Git for Windows' default) would make
            // every file read as not canonically formatted.
            .args([
                "-c",
                "core.autocrlf=false",
                "clone",
                "--quiet",
                "--depth",
                "1",
                "--branch",
                &candidate,
                url,
            ])
            .arg(&clone)
            .output();
        match cloned {
            Ok(out) if out.status.success() => {
                refused.clear();
                break;
            }
            Ok(out) => refused = String::from_utf8_lossy(&out.stderr).trim().to_string(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("fetching a package clones it with `git`, which is not on PATH".into());
            }
            Err(e) => return Err(format!("failed to run `git`: {e}")),
        }
    }
    if !refused.is_empty() {
        return Err(format!(
            "could not fetch {name}@{version} from `{source}`:\n{refused}"
        ));
    }
    let root = folder.map_or(clone.clone(), |f| clone.join(f));
    let src = root.join("src");
    let staged = store.with_extension(format!("partial-{unique}"));
    let _ = fs::remove_dir_all(&staged);
    let copied = copy_filtered(&src, &staged, &|p| {
        p.is_dir()
            || (p.parent() == Some(src.as_path()) && is_dependency_path(p))
            || (p.extension().is_some_and(|e| e == "can")
                && !p.to_string_lossy().ends_with("_test.can"))
    })
    .and_then(|()| {
        if !staged.is_dir() {
            return Err(format!(
                "`{source}` is not a Canon package: no `.can` files under `{}src/` at its tag {version}",
                folder.map_or(String::new(), |f| format!("{f}/"))
            ));
        }
        copy_filtered(&root.join("wit"), &staged.join("wit"), &|_| true)
    })
    .and_then(|()| {
        copy_filtered(&root.join("components"), &staged.join("components"), &|p| {
            p.is_dir() || p.extension().is_some_and(|e| e == "wasm")
        })
    });
    let _ = fs::remove_dir_all(&clone);
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&staged);
        return Err(e);
    }
    if fs::rename(&staged, &store).is_err() {
        let _ = fs::remove_dir_all(&staged);
        if !store.is_dir() {
            return Err(format!("could not write `{}`", store.display()));
        }
    }
    Ok(store)
}

/// A repository and the folder of it a source names.
fn split(source: &str) -> (&str, Option<&str>) {
    let scheme = source.find("://").map_or(0, |i| i + 3);
    match source[scheme..].find("//") {
        Some(i) => (
            &source[..scheme + i],
            Some(source[scheme + i + 2..].trim_matches('/')).filter(|f| !f.is_empty()),
        ),
        None => (source, None),
    }
}

/// A dependency entry of a package's sources.
struct Entry {
    name: String,
    version: String,
    path: PathBuf,
    /// The pinned source, for a pin; `None` for a directory.
    pin: Option<String>,
}

/// A package the project reaches, and where it is read from.
struct Reached {
    ns: String,
    version: String,
    dir: PathBuf,
}

fn entries(dir: &Path) -> Result<Vec<Entry>, String> {
    let mut found = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file_name = e.file_name().to_string_lossy().into_owned();
        let Some((name, version)) = file_name.split_once('@') else {
            continue;
        };
        let path = e.path();
        if !crate::loader::valid_pkg_seg(name) || !crate::loader::valid_pkg_version(version) {
            return Err(format!(
                "malformed dependency `{}` (expected `<name>@<version>` with a lowercase kebab name and a semver-ish version)",
                path.display()
            ));
        }
        let pin = path.is_file().then(|| {
            fs::read_to_string(&path)
                .unwrap_or_default()
                .trim()
                .to_string()
        });
        found.push(Entry {
            name: name.to_string(),
            version: version.to_string(),
            path,
            pin,
        });
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Every package `entries` reach, each one's own dependencies included;
/// one version of each.
fn reach(entries: Vec<Entry>, reached: &mut BTreeMap<String, Reached>) -> Result<(), String> {
    for entry in entries {
        if let Some(seen) = reached.get(&entry.name) {
            if seen.version != entry.version {
                return Err(format!(
                    "`{}` is needed at two versions, {} and {} (`{}`); a project holds one",
                    entry.name,
                    seen.version,
                    entry.version,
                    entry.path.display()
                ));
            }
            continue;
        }
        let (ns, dir) = match &entry.pin {
            None => ("local".to_string(), entry.path.clone()),
            Some(source) => (named(source)?.0, fetch(source, &entry.version)?),
        };
        let inner = self::entries(&dir)?;
        reached.insert(
            entry.name,
            Reached {
                ns,
                version: entry.version,
                dir,
            },
        );
        reach(inner, reached)?;
    }
    Ok(())
}

/// A name no other `canon` running now gives its scratch directory.
fn unique() -> String {
    format!("{}-{:?}", std::process::id(), std::thread::current().id())
}

/// `$CANON_INSTALL`, or `~/.canon`.
fn home() -> Result<PathBuf, String> {
    env::var_os("CANON_INSTALL")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".canon")))
        .ok_or_else(|| "neither `CANON_INSTALL` nor `HOME` is set: no place to fetch to".into())
}

/// The latest modification under `dir`, in nanoseconds: a directory
/// dependency edited in place rebuilds the view.
fn newest(dir: &Path) -> u128 {
    let mut latest = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let time = if path.is_dir() {
            newest(&path)
        } else {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos())
        };
        latest = latest.max(time);
    }
    latest
}

/// Copy every file under `from` that `keep` accepts, descending into
/// each directory it accepts, hidden ones aside, to the same place under
/// `to`. A missing `from` copies nothing.
fn copy_filtered(from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    let Ok(read) = fs::read_dir(from) else {
        return Ok(());
    };
    for entry in read.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') || !keep(&path) {
            continue;
        }
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_filtered(&path, &target, keep)?;
        } else {
            fs::create_dir_all(to)
                .map_err(|e| format!("could not create `{}`: {e}", to.display()))?;
            fs::copy(&path, &target)
                .map_err(|e| format!("could not write `{}`: {e}", target.display()))?;
        }
    }
    Ok(())
}
