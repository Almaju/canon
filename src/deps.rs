//! A package's dependencies, as the loader sees them.
//!
//! A dependency is an entry of the package's `src/` whose name carries a
//! version, `<name>@<version>`: a directory holding the other package's
//! sources in place, or a pin — a file whose one line is the git
//! repository the package comes from (`<git-url>`, or
//! `<git-url>//<folder>` for a folder of one), fetched at the tag
//! `v<version>` (`<folder>@v<version>`). Either way the package is
//! imported by its name (`Octets from crypto`). A fetched package lands
//! once in the store, `$CANON_INSTALL/deps/` (`~/.canon/deps/`), and the
//! entries of its own `src/` are followed the same way, so a pin is all a
//! package commits. The loader reads every package a project reaches
//! from a view, `$CANON_INSTALL/views/<sources>/<ns>/<name>@<version>/`,
//! rebuilt when what it reaches changes; the namespace is the
//! repository's owner (`local` for a directory).

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use crate::reading::{sheets, unbound};
use crate::score::conducted;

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
    if entries(&root).is_empty() {
        return Ok(None);
    }
    let reached = reached(&root.to_string_lossy(), "")?;
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    let view = home()?
        .join("views")
        .join(format!("{:016x}", hasher.finish()));
    let stamp: String = reached
        .iter()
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
    for pkg in &reached {
        let target = fresh
            .join(&pkg.ns)
            .join(format!("{}@{}", pkg.name, pkg.version));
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

/// Fetch the package in the folder `folder` of the repository `url`, at one of
/// `tags`, as `place` in the store, unless it is there already. Returns its
/// store directory, the package laid out as the loader reads it, its own
/// dependencies among its entries, or what `git` says.
fn fetch(url: &str, folder: &str, place: &str, tags: &[&str]) -> Result<PathBuf, [String; 2]> {
    let told = |fault: String| [fault, String::new()];
    let store = home().map_err(told)?.join("deps").join(place);
    if store.is_dir() {
        return Ok(store);
    }
    let unique = unique();
    let clone = env::temp_dir().join(format!("canon-fetch-{unique}"));
    let _ = fs::remove_dir_all(&clone);
    let mut refused = String::new();
    for tag in tags {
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
                tag,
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
                return Err(told(
                    "fetching a package clones it with `git`, which is not on PATH".into(),
                ));
            }
            Err(e) => return Err(told(format!("failed to run `git`: {e}"))),
        }
    }
    if !refused.is_empty() {
        return Err([String::new(), refused]);
    }
    let root = clone.join(folder);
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
                "`{url}` is not a Canon package: no `.can` files under its `{}` at its tag {}",
                Path::new(folder).join("src").display(),
                tags[tags.len() - 1]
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
        return Err(told(e));
    }
    if fs::rename(&staged, &store).is_err() {
        let _ = fs::remove_dir_all(&staged);
        if !store.is_dir() {
            return Err(told(format!("could not write `{}`", store.display())));
        }
    }
    Ok(store)
}

/// A package the project reaches, and where it is read from.
pub struct Reached {
    pub ns: String,
    pub name: String,
    pub version: String,
    dir: PathBuf,
}

/// The dependencies among what `dir` holds: the name of each, where it is, and
/// the source it pins, `""` for a directory.
fn entries(dir: &Path) -> Vec<[String; 3]> {
    let found = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = found.map(|e| e.path()).collect();
    found.retain(|path| is_dependency_path(path));
    found.sort();
    let entry = |path: PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let pin = fs::read_to_string(&path).unwrap_or_default();
        [name.into_owned(), path.display().to_string(), pin]
    };
    found.into_iter().map(entry).collect()
}

/// Every package reached from the sources at `start`, or from the package that
/// `start` names when it has a `version`, each one's own dependencies
/// included, one version of each, by name: `canonc` says which to read
/// (`canonc/src/pins/pin-movement.can`).
pub fn reached(start: &str, version: &str) -> Result<Vec<Reached>, String> {
    let open = |asked: &&str| {
        let dir = match unbound(asked)[..] {
            [_, dir] => Ok(dir.into()),
            [url, folder, place, ref tags @ ..] => fetch(url, folder, place, tags),
            _ => Err(Default::default()),
        };
        let [fault, refused] = dir.as_ref().err().cloned().unwrap_or_default();
        let dir = dir.unwrap_or_default();
        let entries = entries(&dir).into_iter();
        let entries = entries.map(|entry| sheets(entry.iter().map(String::as_str)));
        let said = [dir.to_string_lossy().into_owned(), fault, refused];
        let said: Vec<String> = said.into_iter().chain(entries).collect();
        sheets([&sheets(said.iter().map(String::as_str))[..]])
    };
    let answer = conducted("pins", vec![sheets([start, version])], &mut |_, asked| {
        asked.iter().map(open).collect()
    });
    let parts = unbound(&answer);
    let ["pins", rows @ ..] = &parts[..] else {
        return Err(parts.last().unwrap_or(&"").to_string());
    };
    let row = |row: &&str| {
        let [name, ns, _, dir, _, version] = unbound(unbound(row)[0])[..] else {
            unreachable!("a package has six parts");
        };
        Reached {
            ns: ns.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            dir: dir.into(),
        }
    };
    let mut reached: Vec<Reached> = rows.iter().map(row).collect();
    if version.is_empty() {
        reached.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(reached)
}

/// A name no other `canon` running now gives its scratch directory.
fn unique() -> String {
    format!("{}-{:?}", std::process::id(), std::thread::current().id())
}

/// `$CANON_INSTALL`, or `~/.canon`.
pub fn home() -> Result<PathBuf, String> {
    env::var_os("CANON_INSTALL")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".canon")))
        .ok_or_else(|| "neither `CANON_INSTALL` nor `HOME` is set: no place to fetch to".into())
}

/// The latest modification of `path` and what it holds, in nanoseconds:
/// a directory dependency edited in place rebuilds the view. A file moved
/// or deleted keeps no date of its own, but its folder has one.
fn newest(path: &Path) -> u128 {
    let own = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let held = fs::read_dir(path).into_iter().flatten().flatten();
    held.map(|entry| newest(&entry.path())).fold(own, u128::max)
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
