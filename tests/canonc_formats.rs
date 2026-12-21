//! The self-hosted compiler (`canonc/`) formats every Canon program of
//! the repository — the standard library, the examples, the docs app, the
//! tests and itself — leaving out only `tests/checker/fail/`, whose
//! programs are wrong on purpose. Given `format` after the path, its
//! entry parses the file and prints it back in canonical form
//! (`canonc/src/typeset.can`), so every file, being canonical, comes back
//! unchanged: the tree holds the whole program, and canonc lays it out as
//! the reference formatter does.

use std::path::{Path, PathBuf};
use std::process::Command;

fn assert_round_trips(path: &Path) {
    // `canonc` compiled by the reference generator, which builds it
    // faster than it builds itself.
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .env("CANON_REFERENCE", "1")
        .args([
            "run",
            "canonc",
            path.to_str().expect("utf-8 path"),
            "format",
        ])
        .output()
        .expect("canon run canonc");
    assert!(
        out.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let printed = String::from_utf8(out.stdout).expect("utf-8 stdout");
    let source = std::fs::read_to_string(path).expect("read source");
    assert_eq!(printed.trim_end(), source.trim_end(), "{}", path.display());
}

/// Every `.can` file under `dir`, past build outputs and vendored deps.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "build" | "deps" | "fail") {
                sources(&path, found);
            }
        } else if name.ends_with(".can") {
            found.push(path);
        }
    }
}

#[test]
fn canonc_formats_every_program() {
    let mut paths = Vec::new();
    for dir in ["canonc", "docs", "examples", "packages", "tests"] {
        sources(Path::new(dir), &mut paths);
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for chunk in paths.chunks(paths.len().div_ceil(threads)) {
            scope.spawn(|| chunk.iter().for_each(|path| assert_round_trips(path)));
        }
    });
}
