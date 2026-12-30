//! Shared helpers for fixture-based integration tests.
//!
//! Tests in `tests/checker_fixtures.rs` (and friends) walk a directory
//! of `.can` source files and assert one of two outcomes per fixture:
//!
//!   * Files under `tests/fixtures/<phase>/ok/` must compile cleanly
//!     (the chosen pipeline phase produces no errors).
//!   * Files under `tests/fixtures/<phase>/fail/` must produce errors
//!     that match a sibling golden `.stderr` file exactly.
//!
//! The golden file approach is borrowed from Rust's `trybuild`: when
//! the error format changes intentionally, re-run the test suite with
//! `CANON_UPDATE_FIXTURES=1` to rewrite every `.stderr` file from the
//! actual output. The diff in `git status` then becomes the review
//! surface for "did the error wording change in a sensible way?".
//!
//! Errors are formatted as a single line per error, in the same shape
//! `canon check` emits to stderr:
//!
//! ```text
//! error[<fixture-path>:<line>:<column>]: <message>
//! ```
//!
//! The path component is the fixture path *as passed to the harness*
//! (a workspace-relative path), so output is portable across machines.
//!
//! NOTE: this file lives in `tests/common/mod.rs` so it can be imported
//! by multiple integration-test binaries via `mod common;`. The standard
//! `tests/foo.rs` layout treats each top-level file as a separate crate,
//! so a shared module needs the `common/` subdirectory shape to avoid
//! cargo creating a separate `common` test binary.
#![allow(dead_code)]

use canon::checker;
use canon::error::CanonError;
use canon::loader;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Where a server started by a test listens: the system picks the port.
pub const ANY_ADDRESS: &str = "127.0.0.1:0";

/// Start a server on `ANY_ADDRESS`, and give the address it says it
/// listens on. A port picked beforehand could go to another program first.
pub fn serve(command: &mut Command) -> (Child, String) {
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the server");
    let mut lines = BufReader::new(child.stderr.take().expect("its stderr")).lines();
    let mut said = String::new();
    for line in lines.by_ref().map_while(Result::ok) {
        if let Some((_, address)) = line.split_once("listening on http://") {
            let address = address.to_string();
            std::thread::spawn(move || {
                lines
                    .map_while(Result::ok)
                    .for_each(|line| eprintln!("server: {line}"))
            });
            return (child, address);
        }
        said += &line;
        said.push('\n');
    }
    let _ = child.wait();
    panic!("the server never listened:\n{said}");
}

/// Path to the `canon` binary built for this test run. Cargo populates
/// `CARGO_BIN_EXE_<name>` when compiling integration tests so the harness
/// always invokes the exact build artefact the test belongs to (no PATH
/// lookup, no need to `cargo install`).
pub fn canon_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

/// Runs the lexer + parser + checker on a fixture file, returning the
/// formatted error output (one error per line) — or an empty string
/// when the fixture checks cleanly.
///
/// Uses the real `loader::load_module`, so fixtures may `use canon/...`
/// and exercise the same import machinery `canon check` does.
pub fn run_check_fixture(fixture_path: &Path) -> String {
    let display_path = fixture_display_path(fixture_path);
    match loader::load_module(fixture_path) {
        Ok(loaded) => {
            // `canon check`'s errors but the format phase: a fixture may
            // be non-canonical to reach the error it tests.
            format_errors(&display_path, &checker::check_semantics(&loaded))
        }
        Err(err) => format_single_error(&display_path, &err),
    }
}

/// Captured result of running an `canon` subcommand on a fixture file.
pub struct RunOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

/// Invokes the `canon` binary on a fixture with the given subcommand
/// (e.g. `"run"`, `"test"`, `"check"`) and returns its captured output.
///
/// The fixture path is passed as the first positional argument; any
/// additional arguments are appended in order.
pub fn run_canon_subcommand(subcommand: &str, fixture: &Path, extra_args: &[&str]) -> RunOutput {
    let mut cmd = Command::new(canon_binary());
    cmd.arg(subcommand).arg(fixture);
    for a in extra_args {
        cmd.arg(a);
    }
    // Don't propagate the update flag into the subprocess. The harness
    // *invoking* the subprocess interprets it (to write goldens); the
    // subprocess itself should run with clean defaults.
    cmd.env_remove("CANON_UPDATE_FIXTURES");

    let output = cmd
        .output()
        .unwrap_or_else(|e| panic!("failed to spawn `canon`: {}", e));
    RunOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        exit_code: output.status.code(),
    }
}

/// Walks a fixture directory, returning every `.can` file found, sorted
/// alphabetically so failure reports are stable run-to-run.
pub fn collect_fixtures(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("could not read fixture dir `{}`: {}", dir.display(), e))
        .filter_map(|entry| entry.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("can"))
        .collect();
    files.sort();
    files
}

/// Compares actual error output against a golden `.stderr` file.
///
/// Returns `Ok(())` on match. Returns an `Err(String)` describing the
/// mismatch otherwise — including the diff-style "expected vs actual"
/// block that the harness prints in its panic message.
///
/// When the env var `CANON_UPDATE_FIXTURES` is set, this *writes*
/// `actual` to `golden_path` instead of comparing, and returns `Ok`.
/// The convention matches `trybuild`'s `TRYBUILD=overwrite`.
pub fn compare_or_update_golden(
    golden_path: &Path,
    actual: &str,
) -> std::result::Result<(), String> {
    if std::env::var_os("CANON_UPDATE_FIXTURES").is_some() {
        fs::write(golden_path, actual).map_err(|e| {
            format!(
                "could not write golden file `{}`: {}",
                golden_path.display(),
                e
            )
        })?;
        return Ok(());
    }

    let expected = match fs::read_to_string(golden_path) {
        Ok(s) => s,
        Err(_) => {
            return Err(format!(
                "missing golden file `{}`\n\
                 run the test suite with CANON_UPDATE_FIXTURES=1 to create it.\n\
                 actual output:\n{}",
                golden_path.display(),
                indent(actual, "  | "),
            ));
        }
    };

    if normalize(&expected) == normalize(actual) {
        return Ok(());
    }

    Err(format!(
        "golden mismatch for `{}`\n\
         expected:\n{}\n\
         actual:\n{}\n\
         to accept this change, re-run with CANON_UPDATE_FIXTURES=1",
        golden_path.display(),
        indent(&expected, "  | "),
        indent(actual, "  | "),
    ))
}

/// Convert a filesystem path to the display form used inside error
/// messages and golden files. We strip the workspace prefix so the
/// `.stderr` is portable across checkouts.
fn fixture_display_path(p: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    match p.strip_prefix(&cwd) {
        Ok(rel) => rel.display().to_string(),
        Err(_) => p.display().to_string(),
    }
}

fn format_errors(display_path: &str, errors: &[CanonError]) -> String {
    let mut out = String::new();
    for err in errors {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format_one(display_path, err));
    }
    out
}

fn format_single_error(display_path: &str, err: &CanonError) -> String {
    format_one(display_path, err)
}

fn format_one(display_path: &str, err: &CanonError) -> String {
    let span = err.span();
    format!(
        "error[{}:{}:{}]: {}",
        display_path,
        span.line,
        span.column,
        err.message()
    )
}

/// Trim trailing whitespace on every line + drop the final newline,
/// so cosmetic differences don't fail tests. A trailing newline in
/// the golden file is benign; we never produce one in actual output.
fn normalize(s: &str) -> String {
    s.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

pub fn indent(s: &str, prefix: &str) -> String {
    s.lines()
        .map(|line| format!("{}{}", prefix, line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A raw HTTP/1.1 response with a chunked body rejoined: the head, a
/// blank line, and the body bytes — how a streamed response reads once
/// the wire framing is gone. Any other response comes back as is.
pub fn unchunked(raw: String) -> String {
    let Some((head, mut rest)) = raw.split_once("\r\n\r\n") else {
        return raw;
    };
    if !head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return raw;
    }
    let mut body = String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if size == 0 || after.len() < size {
            break;
        }
        body.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    format!("{head}\r\n\r\n{body}")
}

/// Copy the dependencies of `example` (a directory of the repository,
/// such as `examples/notes-api`) into `project`: each `<name>@<version>`
/// entry of its sources, and the bindings of its `bindgen/`.
pub fn vendor_from(example: &str, project: &Path) {
    fn copy(from: &Path, to: &Path) {
        if from.is_file() {
            std::fs::copy(from, to).expect("copy dependency");
            return;
        }
        std::fs::create_dir_all(to).expect("create dependency dir");
        for entry in std::fs::read_dir(from)
            .expect("read dependency dir")
            .flatten()
        {
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(example);
    let src = root.join("src");
    let sources = if src.is_dir() { src } else { root.clone() };
    std::fs::create_dir_all(project).expect("create project");
    for entry in std::fs::read_dir(&sources).expect("read sources").flatten() {
        if entry.file_name().to_string_lossy().contains('@') {
            copy(&entry.path(), &project.join(entry.file_name()));
        }
    }
    if root.join("bindgen").is_dir() {
        copy(&root.join("bindgen"), &project.join("bindgen"));
    }
}

/// Every `.can` file under `dir`.
pub fn can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// `canonc` built for the test `name`, entered at `main` instead.
pub fn canonc_entered(name: &str, main: &str) -> PathBuf {
    let package = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(name)
        .join("canonc");
    let _ = fs::remove_dir_all(&package);
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("canonc/src");
    let mut files = Vec::new();
    can_files(&from, &mut files);
    files.retain(|path| !path.to_string_lossy().ends_with("_test.can"));
    for path in files {
        let to = package.join("src").join(path.strip_prefix(&from).unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&path, to).unwrap();
    }
    fs::write(package.join("src/main.can"), main).unwrap();
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let built = canon.arg("build").arg(&package).output().unwrap();
    assert!(built.status.success(), "{built:?}");
    package.join("build/canonc.wasm")
}

/// The file at `path`, then those of `others` that are in its folder.
pub fn beside(path: &Path, others: &[PathBuf]) -> canon::reading::Shelf {
    let filed = |path: &Path, file: u32| canon::reading::Filed {
        place: path.file_name().unwrap().to_string_lossy().into_owned(),
        file,
        text: fs::read_to_string(path).expect("read the file").into(),
        path: path.to_path_buf(),
        ..Default::default()
    };
    let others = { others.iter() }
        .filter(|other| *other != path && other.parent() == path.parent())
        .zip(2..)
        .map(|(other, file)| filed(other, file));
    let files: Vec<_> = std::iter::once(filed(path, 1)).chain(others).collect();
    canon::reading::Shelf {
        owner: "tests".to_string(),
        entries: (1..=files.len()).collect(),
        files,
    }
}

/// What `source` declares, packed, on its own.
pub fn parsed(source: &str) -> String {
    let shelf = canon::reading::Shelf {
        owner: "tests".to_string(),
        files: vec![canon::reading::Filed {
            place: "main.can".to_string(),
            file: 1,
            text: source.into(),
            path: "main.can".into(),
            ..Default::default()
        }],
        entries: vec![1],
    };
    let read = shelf.asked("read", "");
    read.expect("the source reads").remove(0)
}

/// A file that `canon bindgen` writes.
pub struct Bound {
    pub path: String,
    pub content: String,
}

/// What `canon bindgen` writes of the WIT at `input`, and what it leaves out;
/// or why it refuses.
pub fn bindgen(input: &Path) -> Result<(Vec<Bound>, String), String> {
    static NTH: AtomicUsize = AtomicUsize::new(0);
    let nth = NTH.fetch_add(1, Ordering::Relaxed);
    let name = format!("canon_bindgen_{}_{nth}", std::process::id());
    let out = std::env::temp_dir().join(name);
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let told = canon.arg("bindgen").arg(input).arg("-o").arg(&out).output();
    let told = told.expect("run canon");
    let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim_end().to_string();
    if !told.status.success() {
        return Err(said(&told.stderr));
    }
    let written = said(&told.stdout);
    let paths = written
        .lines()
        .map(|line| line.trim_start_matches("wrote: "));
    let bound = |path: &str| Bound {
        path: Path::new(path)
            .strip_prefix(&out)
            .unwrap()
            .display()
            .to_string(),
        content: fs::read_to_string(path).expect("read a binding"),
    };
    let bound = paths.map(bound).collect();
    let _ = fs::remove_dir_all(&out);
    Ok((bound, said(&told.stderr)))
}
