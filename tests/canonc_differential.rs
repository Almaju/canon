//! The self-hosted compiler against the reference, and alone.
//!
//! `CANON_REFERENCE=0` has `canon` generate with `canonc` only, a refusal
//! ending the run; `CANON_REFERENCE=1` with the reference only. The fixpoint
//! (`canonc_self_hosts.rs`) proves `canonc` is self-consistent, and this
//! that it computes what Canon means:
//!
//! - every program of `tests/runtime/` prints its golden output, and every
//!   example of a `*_test.can` holds;
//! - each program of `tests/canonc/` has a passage `Nothing -> Answer`, or
//!   its own `Run -> 0`, and does the same through both. Drop a `.can` file
//!   there to extend the corpus;
//! - each server of `tests/canonc/http/` answers the same through both, and
//!   each page of `tests/canonc/web/` renders the same.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The generators `canon` is asked for, by what `CANON_REFERENCE` holds.
const CANONC: &str = "0";
const REFERENCE: &str = "1";

fn canon(generator: &str) -> Command {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    canon.env("CANON_REFERENCE", generator);
    canon
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// An empty folder for the test to write in.
fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("canonc-differential")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create the folder");
    path
}

fn programs(dir: &str, suffix: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(root().join(dir))
        .expect("the corpus exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.to_string_lossy().ends_with(suffix))
        .collect();
    found.sort();
    assert!(!found.is_empty(), "{dir} has programs");
    found
}

/// Fails with what `check` finds wrong in each of `paths`, all looked at.
fn each(paths: &[PathBuf], check: impl Fn(&Path) -> Result<(), String> + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let work = || {
            let mut wrong = vec![];
            while let Some(path) =
                paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            {
                if let Err(why) = check(path) {
                    wrong.push(format!("{}: {why}", path.display()));
                }
            }
            wrong
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker panicked"))
            .collect()
    });
    assert!(
        wrong.is_empty(),
        "{} of {} go wrong:\n{}",
        wrong.len(),
        paths.len(),
        wrong.join("\n")
    );
}

fn told(out: &Output) -> String {
    let [stdout, stderr] = [&out.stdout, &out.stderr].map(|of| String::from_utf8_lossy(of));
    format!("{:?}\n{stdout}{stderr}", out.status.code())
}

#[test]
fn canonc_agrees_with_the_reference_compiler() {
    each(&programs("tests/canonc", ".can"), |path| {
        let name = path.file_name().expect("a name").to_string_lossy();
        let source = fs::read_to_string(path).expect("read the program");
        // A folder of its own: `canon run` loads a file's siblings.
        let alone = scratch(&format!("answers/{name}")).join(&*name);
        let source = match source.contains("Run -> 0") {
            true => source,
            false => {
                let entry = "Run -> 0 ! Output\n  ! new Output = old Output then Answer()\n";
                canon::syntax::format(&format!("{source}\n{entry}")).expect("the program parses")
            }
        };
        fs::write(&alone, source).expect("write the program");
        let [ours, theirs] = [CANONC, REFERENCE].map(|generator| {
            let out = canon(generator).arg("run").arg(&alone).output();
            out.expect("canon run")
        });
        let is_run = matches!(theirs.status.code(), Some(0 | 1));
        match is_run && (ours.status, &ours.stdout) == (theirs.status, &theirs.stdout) {
            true => Ok(()),
            false => Err(format!(
                "canonc {}the reference {}",
                told(&ours),
                told(&theirs)
            )),
        }
    });
}

#[test]
fn canonc_runs_the_runtime_programs() {
    each(&programs("tests/runtime", ".can"), |path| {
        let golden = fs::read_to_string(path.with_extension("stdout")).unwrap_or_default();
        let out = canon(CANONC)
            .arg("run")
            .arg(path)
            .output()
            .expect("canon run");
        match out.status.success() && String::from_utf8_lossy(&out.stdout) == golden {
            true => Ok(()),
            false => Err(told(&out)),
        }
    });
}

#[test]
fn canonc_runs_the_test_files() {
    let files: Vec<PathBuf> = ["tests/canon", "packages/canon/src", "canonc/src"]
        .iter()
        .flat_map(|dir| programs(dir, "_test.can"))
        .collect();
    each(&files, |path| {
        let out = canon(CANONC)
            .arg("test")
            .arg(path)
            .output()
            .expect("canon test");
        match out.status.success() {
            true => Ok(()),
            false => Err(told(&out)),
        }
    });
}

/// A server is asked once through each generator, and must give the same
/// status, headers and body.
#[test]
fn canonc_serves_what_the_reference_serves() {
    each(&programs("tests/canonc/http", ".can"), |path| {
        let answers = [CANONC, REFERENCE].map(|generator| {
            let mut run = canon(generator);
            run.arg("run")
                .arg(path)
                .args(["--addr", common::ANY_ADDRESS]);
            let (mut server, address) = common::serve(&mut run);
            let answer = answer(&address);
            let _ = server.kill();
            let _ = server.wait();
            answer
        });
        match answers[0].is_ok() && answers[0] == answers[1] {
            true => Ok(()),
            false => Err(format!(
                "canonc {:?}\nthe reference {:?}",
                answers[0], answers[1]
            )),
        }
    });
}

/// A page is driven through `init`, then `update` with each message, and
/// must render the same HTML at every step.
#[test]
fn canonc_renders_what_the_reference_renders() {
    each(&programs("tests/canonc/web", ".can"), |path| {
        let messages = ["", "Increment", "Increment", "Decrement", "Rename", "Other"];
        let name = path.file_stem().expect("a name").to_string_lossy();
        let package = scratch(&format!("web/{name}"));
        fs::create_dir_all(package.join("src")).expect("create the package");
        fs::copy(path, package.join("src/main.can")).expect("copy the page");
        renders_alike(&package, &messages)
    });
    let examples: [(&str, &[&str]); 3] = [
        (
            "markdown-web",
            &["", r#""guide""#, r#""intro""#, r#""nope""#, "Show:guide"],
        ),
        (
            "tic-tac-toe",
            &[
                "",
                r#"{"play":1}"#,
                r#"{"play":5}"#,
                r#"{"play":2}"#,
                r#"{"play":9}"#,
                r#"{"play":3}"#,
                r#"{"play":"x"}"#,
                r#""reset""#,
            ],
        ),
        (
            "todo-fullstack",
            &[
                "",
                r#"{"add":"milk"}"#,
                r#"{"add":"eggs"}"#,
                r#"{"toggle":1}"#,
                r#"{"path":"/faites"}"#,
                r#"{"path":"/actives"}"#,
                r#"{"delete":2}"#,
                r#"{"path":"/"}"#,
                r#"{"load":"[{\"done\":true,\"title\":\"x\"}]"}"#,
                r#""clear""#,
            ],
        ),
    ];
    for (example, messages) in examples {
        let package = scratch(&format!("web/{example}"));
        copied(&root().join("examples").join(example), &package);
        renders_alike(&package, messages).unwrap_or_else(|why| panic!("{example}: {why}"));
    }
}

fn renders_alike(package: &Path, messages: &[&str]) -> Result<(), String> {
    let name = package.file_name().expect("a name").to_string_lossy();
    let built = package.join(format!("build/{name}.wasm"));
    let [ours, theirs] = [CANONC, REFERENCE].map(|generator| {
        let out = canon(generator).arg("build").arg(package).output();
        let out = out.expect("canon build");
        match out.status.success() {
            true => rendered(&fs::read(&built).expect("the web module"), messages),
            false => Err(told(&out)),
        }
    });
    match ours.is_ok() && ours == theirs {
        true => Ok(()),
        false => Err(format!("canonc {ours:?}\nthe reference {theirs:?}")),
    }
}

/// `from` copied into `to`, folders and all.
fn copied(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create the copy");
    for entry in fs::read_dir(from).expect("read the folder") {
        let path = entry.expect("dir entry").path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copied(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy a file");
        }
    }
}

/// The HTML a web module's `view` gives after `init`, then after each of
/// `messages` in turn (an empty one renders without an update).
fn rendered(bytes: &[u8], messages: &[&str]) -> Result<Vec<String>, String> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, bytes).map_err(|e| format!("invalid: {e}"))?;
    let mut store = wasmtime::Store::new(&engine, ());
    let mut linker = wasmtime::Linker::new(&engine);
    linker
        .define_unknown_imports_as_traps(&module)
        .map_err(|e| format!("imports: {e}"))?;
    let instance = linker
        .instantiate(&mut store, &module)
        .map_err(|e| format!("does not instantiate: {e}"))?;
    let init = instance
        .get_typed_func::<(), i64>(&mut store, "init")
        .map_err(|e| format!("init: {e}"))?;
    let update = instance
        .get_typed_func::<(i64, i32, i32), i64>(&mut store, "update")
        .or_else(|_| instance.get_typed_func::<(i64, i32, i32), i64>(&mut store, "update-json"))
        .map_err(|e| format!("update: {e}"))?;
    let view = instance
        .get_typed_func::<i64, (i32, i32)>(&mut store, "view")
        .map_err(|e| format!("view: {e}"))?;
    let alloc = instance
        .get_typed_func::<i32, i32>(&mut store, "alloc")
        .map_err(|e| format!("alloc: {e}"))?;
    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or("no memory export")?;
    let mut model = init
        .call(&mut store, ())
        .map_err(|e| format!("init: {e}"))?;
    let mut pages = vec![];
    for msg in messages.iter().copied() {
        if !msg.is_empty() {
            let ptr = alloc
                .call(&mut store, msg.len() as i32)
                .map_err(|e| format!("alloc: {e}"))?;
            memory
                .write(&mut store, ptr as usize, msg.as_bytes())
                .map_err(|e| format!("write: {e}"))?;
            model = update
                .call(&mut store, (model, ptr, msg.len() as i32))
                .map_err(|e| format!("update {msg}: {e}"))?;
        }
        let (ptr, len) = view
            .call(&mut store, model)
            .map_err(|e| format!("view: {e}"))?;
        let mut html = vec![0u8; len as usize];
        memory
            .read(&store, ptr as usize, &mut html)
            .map_err(|e| format!("read: {e}"))?;
        pages.push(String::from_utf8_lossy(&html).into_owned());
    }
    Ok(pages)
}

/// The response to a `POST /items?q=1` carrying an `x-name` header and
/// a body, without its `date` header, once the server listens.
fn answer(addr: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(b"POST /items?q=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nx-name: ada\r\ncontent-length: 5\r\n\r\nhello")
        .map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    Ok(response
        .lines()
        .filter(|line| !line.starts_with("date:"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// `EnvironmentVariable` reads the list `wasi:cli/environment` gives.
#[test]
fn canonc_reads_environment_variables() {
    let program = scratch("environment").join("main.can");
    fs::write(
        &program,
        r#"Option(EnvironmentVariable) -> Seen
  Seen = "unset" when Option = Nothing
  Seen = EnvironmentVariable when Option = EnvironmentVariable

Run -> 0 ! Environment & Output
  ! new Output
    = old Output
        then Seen(EnvironmentVariable("CANONC_PROBE_SET"))
        then Seen(EnvironmentVariable("CANONC_PROBE_UNSET"))

Seen = Text
"#,
    )
    .expect("write the program");
    let out = canon(CANONC)
        .arg("run")
        .arg(&program)
        .env("CANONC_PROBE_SET", "found")
        .env_remove("CANONC_PROBE_UNSET")
        .output()
        .expect("canon run");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "found\nunset\n",
        "{}",
        told(&out)
    );
}
