//! `canon doc` — the generated guide to a package
//! (docs/src/getting-started/building-and-running.md, § Doc).
//!
//! `canonc` writes it (`canonc/src/guide/`), from the sources alone: this
//! file hands them over and puts the pages it answers on disk.

use std::fs;
use std::path::{Path, PathBuf};

use crate::codegen::canonc::said;
use crate::loader::{bundled_package, PRELUDE};
use crate::reading::{sheets, stretch, unbound};

/// What `canon doc` writes for one package.
pub struct Api {
    pub package: String,
    /// Every name with a page, alphabetically: the package's whole
    /// reserved-name surface.
    pub names: Vec<String>,
    /// The files of its guide, each a path and what it holds.
    files: Vec<(String, String)>,
}

/// Read a package: every `.can` file under `root`, its `src/`, those of
/// the prelude for what its names are, and the README beside `root`, whose
/// programs give its names their values. `bindgen/` is derived and
/// shadowed by `src/`, the same rule the loader applies. In a site, each
/// page links back to the site's index.
pub fn build(package: &str, root: &Path, in_site: bool) -> Result<Api, String> {
    let up = "../".repeat(package.matches('/').count() + 1);
    let up = if in_site { up } else { String::new() };
    let mut handed = vec![up, package.to_string()];
    let mut hand = |role: &str, place: &str, source: String| {
        handed.extend([role.to_string(), place.to_string(), source]);
    };
    if package != PRELUDE {
        let library = bundled_package(PRELUDE).map_or(&[][..], |p| p.files);
        for file in library.iter().filter(|f| !f.path.contains('@')) {
            hand("library", file.path, file.written.to_string());
        }
    }
    let mut paths = Vec::new();
    collect_can_files(root, &mut paths);
    paths.sort();
    for path in paths {
        let place = path.to_string_lossy();
        let source = fs::read_to_string(&path).map_err(|e| format!("{place}: {e}"))?;
        let role = ["own", "test"][usize::from(place.ends_with("_test.can"))];
        hand(role, &place, source);
    }
    if let Ok(source) = fs::read_to_string(root.with_file_name("README.md")) {
        hand("readme", "README.md", source);
    }
    let handed = sheets(handed.iter().map(String::as_str));
    let answer = said("guide", handed).ok_or("canonc: trapped")?;
    if let Some(refusal) = answer.strip_prefix('!') {
        let (place, fault) = refusal.split_once(": ").unwrap_or_default();
        let (at, message) = fault.split_once(' ').unwrap_or_default();
        let source = fs::read_to_string(place).unwrap_or_default();
        let span = stretch(&source, at, 0);
        return Err(format!("{place}:{}:{}: {message}", span.line, span.column));
    }

    let files = files(&answer);
    let names = files.iter().filter_map(|(path, _)| {
        let page = path.strip_prefix("type/")?;
        page.strip_suffix(".html").map(str::to_string)
    });
    Ok(Api {
        package: package.to_string(),
        names: names.collect(),
        files,
    })
}

fn collect_can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// Write what `canonc` answered under `out_dir`, a file after the other.
fn write(files: &[(String, String)], out_dir: &Path) -> std::io::Result<()> {
    for (path, text) in files {
        let to = out_dir.join(path);
        fs::create_dir_all(to.parent().unwrap_or(out_dir))?;
        fs::write(to, text)?;
    }
    Ok(())
}

/// A stale page for a since-deleted type would linger and stay reachable
/// by URL, so the tree is rebuilt from empty.
fn cleared(out_dir: &Path) -> std::io::Result<()> {
    match out_dir.exists() {
        true => fs::remove_dir_all(out_dir),
        false => Ok(()),
    }
}

/// Render `api` into `out_dir`, returning the number of pages written.
pub fn render(api: &Api, out_dir: &Path) -> std::io::Result<usize> {
    cleared(out_dir)?;
    write(&api.files, out_dir)?;
    Ok(1 + api.names.len())
}

/// Render several packages as one site: each under `<out_dir>/<name>/`
/// with a link back up, and an index listing them. Returns the number
/// of pages written.
pub fn render_site(apis: &[Api], out_dir: &Path) -> std::io::Result<usize> {
    cleared(out_dir)?;
    let mut pages = 1;
    let mut listed = Vec::new();
    for api in apis {
        write(&api.files, &out_dir.join(&api.package))?;
        pages += 1 + api.names.len();
        listed.extend([api.package.clone(), api.names.join(" ")]);
    }
    let answer = said("site", sheets(listed.iter().map(String::as_str))).unwrap_or_default();
    write(&files(&answer), out_dir)?;
    Ok(pages)
}

/// The files of an answer: a path, then what it holds.
fn files(answer: &str) -> Vec<(String, String)> {
    let sheets = unbound(answer);
    let (pairs, _) = sheets.as_chunks();
    let file = |[path, text]: &[&str; 2]| (path.to_string(), text.to_string());
    pairs.iter().map(file).collect()
}
