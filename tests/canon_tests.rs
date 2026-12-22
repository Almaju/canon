//! Harness for the Canon-language test suite.
//!
//! Invokes `canon test <dir>` once per test directory — the directory
//! batch mode compiles every `*_test.can` file and runs them all in a
//! single process, sharing the stdlib parse and the wasmtime engine
//! across files (see `cmd_test_dir` in `src/main.rs`). The directories
//! are `tests/canon` (the language) and every shipped package's `src/`
//! (its own tests, which `canon doc` shows as its examples). The
//! subprocess exits non-zero if any file fails to compile or reports a
//! failing test, and its combined output is included in the panic
//! message so the cause of a regression is obvious. Per-file iteration
//! is still available for local debugging via `canon test <file>`.
//!
//! This brings the Canon-language tests under the same `cargo test`
//! umbrella as the checker and runtime fixtures. `just test-can`
//! remains as a convenience wrapper for running them in isolation
//! with prettier output, but the canonical entrypoint is now
//! `cargo test`.
//!
//! Why shell out instead of calling the library? The Canon test
//! framework lives behind the `canon test` subcommand which
//! synthesises a `main`, runs codegen, and hands the resulting
//! component to the WASI runtime. Replicating that machinery
//! in-process would be substantially more code; spawning the
//! binary captures stdout the same way `tests/runtime_fixtures.rs`
//! already does, with the same CARGO_BIN_EXE_canon path resolution.

mod common;

use common::*;
use std::path::Path;
use std::process::Command;

#[test]
fn canon_test_files() {
    run_dir(Path::new("tests/canon"), &[]);
}

/// The prelude's own tests, beside its sources.
#[test]
fn prelude_test_files() {
    run_dir(Path::new("packages/canon/src"), &[]);
}

/// `canon test` compiles with `canonc`; the reference must agree.
#[test]
fn canon_test_files_on_the_reference() {
    run_dir(Path::new("tests/canon"), REFERENCE);
}

#[test]
fn prelude_test_files_on_the_reference() {
    run_dir(Path::new("packages/canon/src"), REFERENCE);
}

const REFERENCE: &[(&str, &str)] = &[("CANON_REFERENCE", "1")];

/// The self-hosted compiler's own tests, beside its sources.
#[test]
fn canonc_test_files() {
    run_dir(Path::new("canonc/src"), &[]);
}

fn run_dir(dir: &Path, envs: &[(&str, &str)]) {
    let output = Command::new(canon_binary())
        .arg("test")
        .arg(dir)
        .envs(envs.iter().copied())
        .output()
        .expect("canon test spawns");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // `[FAIL]` lines in stdout are the per-test failure signal; a
    // non-zero exit covers those plus compile failures (which print to
    // stderr). Either is a suite failure.
    let fail_lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.contains("[FAIL]"))
        .collect();

    if !output.status.success() || !fail_lines.is_empty() {
        panic!(
            "`canon test {}` failed: exited with {:?}, {} test(s) reported [FAIL]\nstdout:\n{}\nstderr:\n{}",
            dir.display(),
            output.status.code(),
            fail_lines.len(),
            indent(&stdout, "  | "),
            indent(&stderr, "  | "),
        );
    }
}
