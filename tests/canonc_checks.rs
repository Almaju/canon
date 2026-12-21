//! The self-hosted compiler (`canonc/`) checks programs as the reference
//! checker does, one rule at a time. Given `check` after the path, its
//! entry parses the file and prints one diagnostic per line
//! (`canonc/src/verdict.can`). Every line must be one the reference
//! prints for that file, and the programs the reference accepts must get
//! none. A file canonc cannot parse prints its parse error (`expected …`),
//! allowed only on `tests/checker/fail/`. The rules canonc does not know
//! yet leave the reference's other diagnostics unmatched: `FLOOR` counts
//! the fixtures where canonc already finds all of them.

use std::path::{Path, PathBuf};
use std::process::Command;

const FLOOR: usize = 7;

fn checked(path: &Path) -> Vec<String> {
    // `canonc` compiled by the reference generator, which builds it
    // faster than it builds itself.
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .env("CANON_REFERENCE", "1")
        .args(["run", "canonc", path.to_str().expect("utf-8 path"), "check"])
        .output()
        .expect("canon run canonc");
    assert!(
        out.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("utf-8 stdout")
        .lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

/// The messages of a golden `.stderr`, without their `error[file:line:col]: `.
fn expected(path: &Path) -> Vec<String> {
    let golden = std::fs::read_to_string(path.with_extension("stderr")).expect("read golden");
    golden
        .split("error[")
        .filter_map(|error| error.split_once("]: "))
        .map(|(_, message)| message.trim_end().to_string())
        .collect()
}

fn fixtures(dir: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "can"))
        .collect();
    paths.sort();
    paths
}

fn each<T: Send>(paths: &[PathBuf], f: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        paths
            .chunks(paths.len().div_ceil(threads))
            .map(|chunk| scope.spawn(|| chunk.iter().map(|p| f(p)).collect::<Vec<T>>()))
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|handle| handle.join().expect("thread"))
            .collect()
    })
}

#[test]
fn canonc_reports_only_what_the_reference_reports() {
    let paths = fixtures("tests/checker/fail");
    let found = each(&paths, |path| {
        let mut left = expected(path);
        let printed = checked(path);
        if printed.len() == 1 && printed[0].starts_with("expected ") {
            return None;
        }
        for line in &printed {
            let at = left.iter().position(|m| m == line);
            assert!(
                at.is_some(),
                "{}: canonc reports `{line}`, the reference does not",
                path.display()
            );
            left.remove(at.expect("found"));
        }
        Some(!printed.is_empty() && left.is_empty())
    });
    let matched = found.iter().filter(|all| **all == Some(true)).count();
    assert!(
        matched >= FLOOR,
        "canonc finds every diagnostic of {matched} fixtures, below the floor of {FLOOR}"
    );
}

#[test]
fn canonc_accepts_what_the_reference_accepts() {
    let mut paths = fixtures("tests/checker/ok");
    paths.extend(fixtures("tests/runtime"));
    each(&paths, |path| {
        let printed = checked(path);
        assert!(printed.is_empty(), "{}: {printed:?}", path.display());
    });
}
