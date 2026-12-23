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
            std::thread::spawn(move || lines.for_each(drop));
            return (child, address);
        }
        said += &line;
        said.push('\n');
    }
    let _ = child.wait();
    panic!("the server never listened:\n{said}");
}

/// `canon` generates the program with `canonc`, not the reference.
pub fn assert_canonc_compiles(path: &Path) {
    let loaded = loader::load_module(path).expect("load");
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "canonc refused {}",
        path.display()
    );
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

/// `canonc`, compiled once per test binary by the reference generator
/// (which builds it faster than it builds itself) and run in-process:
/// checking `canonc` is most of what `canon run canonc` costs, so a test
/// that hands it hundreds of files pays for it once.
pub struct Canonc {
    component: wasmtime::component::Component,
    linker: wasmtime::component::Linker<CanoncState>,
}

pub struct CanoncState {
    ctx: wasmtime_wasi::WasiCtx,
    table: wasmtime::component::ResourceTable,
}

impl wasmtime_wasi::WasiView for CanoncState {
    fn ctx(&mut self) -> wasmtime_wasi::WasiCtxView<'_> {
        wasmtime_wasi::WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

/// What a run of `canonc` printed, and whether it succeeded.
pub struct CanoncOutput {
    pub stderr: String,
    pub stdout: String,
    pub success: bool,
}

pub fn canonc() -> &'static Canonc {
    static CANONC: std::sync::OnceLock<Canonc> = std::sync::OnceLock::new();
    CANONC.get_or_init(|| {
        // A copy of its own: test binaries may build at the same time.
        let exe = std::env::current_exe().expect("this test binary");
        let package = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("canonc")
            .join(exe.file_stem().expect("a test binary name"));
        let _ = fs::remove_dir_all(&package);
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("canonc/src"),
            &package.join("src"),
        );
        let out = Command::new(canon_binary())
            .env("CANON_REFERENCE", "1")
            .arg("build")
            .arg(&package)
            .output()
            .expect("canon build canonc");
        assert!(
            out.status.success(),
            "canon build canonc: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bytes = fs::read(package.join("build").join(format!(
            "{}.wasm",
            package.file_name().unwrap().to_string_lossy()
        )))
        .expect("read canonc's component");
        // `canon run`'s stacks: canonc walks its input by recursion.
        let mut config = wasmtime::Config::new();
        config.max_wasm_stack(64 * 1024 * 1024);
        config.async_stack_size(66 * 1024 * 1024);
        let engine = wasmtime::Engine::new(&config).expect("engine");
        let mut linker = wasmtime::component::Linker::new(&engine);
        wasmtime_wasi::p3::add_to_linker(&mut linker).expect("link WASI");
        let component =
            wasmtime::component::Component::new(&engine, bytes).expect("canonc's component");
        Canonc { component, linker }
    })
}

impl Canonc {
    /// Runs `canonc` on `args`, as `canon run canonc <args>` does from
    /// the repository's root.
    pub fn run(&self, args: &[&str]) -> CanoncOutput {
        use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
        let stdout = MemoryOutputPipe::new(usize::MAX);
        let stderr = MemoryOutputPipe::new(usize::MAX);
        let ctx = wasmtime_wasi::WasiCtxBuilder::new()
            .args(args)
            .stdout(stdout.clone())
            .stderr(stderr.clone())
            .preopened_dir("/", "/", wasmtime_wasi::FsPerms::ReadOnly)
            .expect("the root directory opens")
            .preopened_dir(".", ".", wasmtime_wasi::FsPerms::ReadOnly)
            .expect("the working directory opens")
            .build();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio");
        let outcome: wasmtime::Result<bool> = runtime.block_on(async {
            let state = CanoncState {
                ctx,
                table: wasmtime::component::ResourceTable::new(),
            };
            let mut store = wasmtime::Store::new(self.component.engine(), state);
            let instance = self
                .linker
                .instantiate_async(&mut store, &self.component)
                .await?;
            let run = instance
                .get_export_index(&mut store, None, "wasi:cli/run@0.3.3")
                .and_then(|run| instance.get_export_index(&mut store, Some(&run), "run"))
                .ok_or_else(|| wasmtime::Error::msg("canonc exports no wasi:cli/run"))?;
            let run: wasmtime::component::TypedFunc<(), (Result<(), ()>,)> =
                instance.get_typed_func(&mut store, run)?;
            let ran = store
                .run_concurrent(async move |store| run.call_concurrent(store, ()).await)
                .await;
            match ran.and_then(|inner| inner) {
                Ok((result,)) => Ok(result.is_ok()),
                Err(err) => match err.downcast::<wasmtime_wasi::I32Exit>() {
                    Ok(exit) => Ok(exit.0 == 0),
                    Err(err) => Err(err),
                },
            }
        });
        let mut stderr = String::from_utf8_lossy(&stderr.contents()).into_owned();
        let success = outcome.unwrap_or_else(|err| {
            stderr.push_str(&format!("{err:?}"));
            false
        });
        CanoncOutput {
            stderr,
            stdout: String::from_utf8_lossy(&stdout.contents()).into_owned(),
            success,
        }
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create dir");
    for entry in fs::read_dir(from).expect("read dir").flatten() {
        let path = entry.path();
        match path.is_dir() {
            true => copy_tree(&path, &to.join(entry.file_name())),
            false => {
                fs::copy(&path, to.join(entry.file_name())).expect("copy file");
            }
        }
    }
}
