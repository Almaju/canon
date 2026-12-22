//! Differential testing of the self-hosted compiler against the reference.
//!
//! Every program under `tests/canonc/` is written in the subset `canonc`
//! compiles and ends in a nullary `Unit => Answer` declaration, with
//! `Answer = Int` or `Answer = String`. Each is compiled twice: `canonc`
//! emits a core module whose `answer` export evaluates the declaration,
//! and the reference compiler runs the same source with a `Unit =>
//! Run { Answer() -> Print(Stdout) }` entry appended. The two answers must
//! agree — the fixpoint (`canonc_self_hosts.rs`) proves `canonc` is
//! self-consistent, and this proves it computes what Canon means.
//!
//! A program with its own `Unit => Run` entry is run whole instead:
//! `canonc`'s module, made a component by `wit-component`, must print
//! what the reference's does and exit with the same code.
//!
//! Drop a `.can` file in the directory to extend the corpus.
//!
//! `canonc` compiles what the host hands it: the text of every declaration
//! the program reaches, the prelude's included (`reachable_source`).
//!
//! `canonc` also meets the `tests/runtime` programs: it may refuse one,
//! but one it accepts must print the golden output.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The CLI on the reference generator: `canonc` itself is compiled by
/// it, and its answers are checked against it.
fn canon() -> Command {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    canon.env("CANON_REFERENCE", "1");
    canon
}

fn scratch(name: &str) -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.push("target");
    path.push("canonc-differential");
    fs::create_dir_all(&path).expect("create tmpdir");
    path.push(name);
    path
}

/// What `canonc` computes for the program's `answer`, rendered the way
/// `Print` renders it — or why it could not. `canonc` is handed what the
/// host gives it: every declaration the program reaches, prelude included.
/// `printed` as canonc labels it: it is handed the source with each
/// name two modules declare respelled (`Now` in the prelude's `time`
/// is `CanonTimeNow`), and an equation's label is its text.
fn as_handed(path: &Path, printed: &str) -> String {
    let Ok(loaded) = canon::loader::load_module(path) else {
        return printed.to_string();
    };
    let entry = match loaded.module.items.get(loaded.entry_items_start) {
        Some(canon::ast::Item::Function(f)) => f.span.file,
        Some(canon::ast::Item::TypeDef(t)) => t.span.file,
        None => return printed.to_string(),
    };
    match loaded.spellings.get(&entry) {
        Some(spellings) => canon::checker::respelled(printed, spellings),
        None => printed.to_string(),
    }
}

fn canonc_answer(path: &Path, is_string: bool, is_program: bool) -> Result<String, String> {
    let loaded = canon::loader::load_module(path).map_err(|e| format!("load: {e:?}"))?;
    let whole = scratch(&format!(
        "{}-{}.whole.can",
        path.parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy(),
        path.file_stem().unwrap().to_string_lossy()
    ));
    fs::write(&whole, canon::checker::reachable_source(&loaded)).expect("write the whole source");
    let out = common::canonc().run(&[whole.to_str().expect("utf-8 path")]);
    if !out.success {
        return Err(format!("canonc failed:\n{}", out.stderr));
    }
    let bytes = core_of(out.stdout.as_bytes())?;
    if is_program {
        return program_output(path, &bytes);
    }
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, &bytes)
        .map_err(|e| format!("canonc's module does not validate: {e}"))?;
    let mut store = wasmtime::Store::new(&engine, ());
    // The effect imports every module carries trap if called: an
    // `answer` is pure.
    let mut linker = wasmtime::Linker::new(&engine);
    linker
        .define_unknown_imports_as_traps(&module)
        .map_err(|e| format!("canonc's imports: {e}"))?;
    let instance = linker
        .instantiate(&mut store, &module)
        .map_err(|e| format!("canonc's module does not instantiate: {e}"))?;
    if is_string {
        let (ptr, len) = instance
            .get_typed_func::<(), (i32, i32)>(&mut store, "answer")
            .map_err(|e| format!("no string `answer` export: {e}"))?
            .call(&mut store, ())
            .map_err(|e| format!("`answer` trapped: {e}"))?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or("canonc's module exports no memory")?;
        let mut out = vec![0u8; len as usize];
        memory
            .read(&store, ptr as usize, &mut out)
            .map_err(|e| format!("string out of bounds: {e}"))?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    } else {
        instance
            .get_typed_func::<(), i64>(&mut store, "answer")
            .map_err(|e| format!("no `answer` export: {e}"))?
            .call(&mut store, ())
            .map(|v| v.to_string())
            .map_err(|e| format!("`answer` trapped: {e}"))
    }
}

/// The module `canonc` printed as hex, or the diagnostic it printed instead.
fn core_of(stdout: &[u8]) -> Result<Vec<u8>, String> {
    let hex = String::from_utf8_lossy(stdout);
    let hex = hex.trim();
    if !hex.starts_with("0061736d") {
        return Err(format!("canonc rejected it: {hex}"));
    }
    Ok((0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex pair"))
        .collect())
}

/// Where a componentized program's output starts and ends on the child
/// test's stdout, between libtest's own lines.
const BEGIN: &str = "<<canonc-program>>";
const END: &str = "<</canonc-program>>";

/// What `canonc`'s module for a `Unit => Run` prints, with its exit
/// code: the module made a component by `wit-component`, then run on
/// Canon's runtime in a child process, so its stdout can be read back.
fn program_output(path: &Path, core: &[u8]) -> Result<String, String> {
    let component = wit_component::ComponentEncoder::default()
        .validate(true)
        .module(core)
        .and_then(|e| e.encode())
        .map_err(|e| format!("canonc's module is not a component: {e:?}"))?;
    let wasm = scratch(&format!(
        "{}-{}.wasm",
        path.parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy(),
        path.file_stem().unwrap().to_string_lossy()
    ));
    fs::write(&wasm, component).expect("write the component");
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "run_the_component_named_in_the_environment"])
        .args(["--nocapture", "--test-threads=1"])
        .env("CANONC_COMPONENT", &wasm)
        .output()
        .expect("run the component");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let printed = stdout
        .split_once(&format!("{BEGIN}\n"))
        .map(|(_, rest)| rest.split(END).next().unwrap_or(rest))
        .ok_or_else(|| format!("the component did not run: {stdout}"))?;
    Ok(format!(
        "{}\nexit {}",
        printed.trim_end_matches('\n'),
        out.status.code().unwrap_or(-1)
    ))
}

/// The child half of `program_output`: runs the component the variable
/// names, framed by the markers. Nothing to do in an ordinary run.
#[test]
fn run_the_component_named_in_the_environment() {
    use std::io::Write;
    let Ok(path) = std::env::var("CANONC_COMPONENT") else {
        return;
    };
    let bytes = fs::read(path).expect("read the component");
    println!("{BEGIN}");
    std::io::stdout().flush().expect("flush");
    canon::runtime::run_component(&bytes, &[]);
    println!("{END}");
}

/// What the reference compiler prints for the same source — with a
/// `Run` entry that prints the answer, unless it has its own.
fn reference_answer(name: &str, source: &str, is_program: bool) -> Result<String, String> {
    // A folder of its own: `canon run` loads a file's siblings.
    let mut path = scratch(&format!("reference-{name}"));
    fs::create_dir_all(&path).expect("create the program's folder");
    path.push(name);
    let source = match is_program {
        false => {
            format!("{source}\nStdout => Run {{\n    Answer() -> Print(Stdout)\n    Ok()\n}}\n")
        }
        true => source.to_string(),
    };
    fs::write(&path, source).expect("write source");
    let out = canon()
        .args(["run", path.to_str().expect("utf-8 path")])
        .output()
        .expect("canon run");
    let printed = String::from_utf8(out.stdout)
        .expect("utf-8 stdout")
        .trim_end_matches('\n')
        .to_string();
    match (is_program, out.status.code()) {
        (true, Some(code @ (0 | 1))) => Ok(format!("{printed}\nexit {code}")),
        (false, Some(0)) => Ok(printed),
        _ => Err(format!(
            "the reference compiler failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        )),
    }
}

#[test]
fn canonc_agrees_with_the_reference_compiler() {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("tests");
    dir.push("canonc");
    let mut programs: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("tests/canonc exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("can"))
        .collect();
    programs.sort();
    assert!(!programs.is_empty(), "the corpus has programs");

    let mut disagreements = Vec::new();
    for path in &programs {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let source = fs::read_to_string(path).expect("read program");
        let is_string = source.contains("Answer = String");
        let is_program = source.contains("=> Run");
        // A folder of its own: the loader reads a file's siblings.
        let mut alone = scratch(&format!("canonc-{name}"));
        fs::create_dir_all(&alone).expect("create the program's folder");
        alone.push(&name);
        fs::write(&alone, &source).expect("write source");
        match (
            canonc_answer(&alone, is_string, is_program),
            reference_answer(&name, &source, is_program),
        ) {
            (Ok(ours), Ok(theirs)) if ours == theirs => {}
            (Ok(ours), Ok(theirs)) => disagreements.push(format!(
                "{name}: canonc says {ours:?}, the reference says {theirs:?}"
            )),
            (Err(e), _) | (_, Err(e)) => disagreements.push(format!("{name}: {e}")),
        }
    }
    assert!(
        disagreements.is_empty(),
        "{}/{} program(s) disagree:\n{}",
        disagreements.len(),
        programs.len(),
        disagreements.join("\n")
    );
}

/// How many `tests/runtime` programs `canonc` must at least accept: raise
/// it as `canonc` grows, so a regression that makes it refuse more is
/// caught too.
const RUNTIME_PROGRAMS_ACCEPTED: usize = 194;

/// `canonc` may refuse a `tests/runtime` program (generics, the prelude,
/// imports are still beyond it), but one it accepts must print the golden
/// output and exit 0: accepted means implemented, here too.
#[test]
fn canonc_runs_the_runtime_programs_it_accepts() {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("tests");
    dir.push("runtime");
    let mut programs: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("tests/runtime exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("can"))
        .collect();
    programs.sort();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let verdicts: Vec<(String, Result<bool, String>)> = std::thread::scope(|scope| {
        programs
            .chunks(programs.len().div_ceil(threads))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|path| {
                            let name = path.file_name().unwrap().to_string_lossy().to_string();
                            let golden = fs::read_to_string(path.with_extension("stdout"))
                                .unwrap_or_default();
                            let want = format!("{}\nexit 0", golden.trim_end_matches('\n'));
                            let verdict = match canonc_answer(path, false, true) {
                                Ok(out) if out == want => Ok(true),
                                Ok(out) => Err(format!("prints {out:?}, not {want:?}")),
                                Err(e) if e.starts_with("canonc rejected it") => Ok(false),
                                Err(e) => Err(e),
                            };
                            (name, verdict)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|handle| handle.join().expect("a worker panicked"))
            .collect()
    });
    let wrong: Vec<String> = verdicts
        .iter()
        .filter_map(|(name, v)| v.as_ref().err().map(|e| format!("{name}: {e}")))
        .collect();
    assert!(
        wrong.is_empty(),
        "canonc accepts but miscompiles:\n{}",
        wrong.join("\n")
    );
    let accepted = verdicts.iter().filter(|(_, v)| v == &Ok(true)).count();
    assert!(
        accepted >= RUNTIME_PROGRAMS_ACCEPTED,
        "canonc accepts {accepted} of {} runtime programs, fewer than {RUNTIME_PROGRAMS_ACCEPTED}",
        programs.len()
    );
}

/// How many `*_test.can` files `canonc` must at least accept.
const TEST_FILES_ACCEPTED: usize = 36;

/// `canonc` builds a test file the way `canon test` does, with an entry
/// that runs each test: one it accepts must print what `canon test` prints
/// for it, and exit the same way.
#[test]
fn canonc_runs_the_test_files_it_accepts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<PathBuf> = ["tests/canon", "packages/canon/src", "canonc/src"]
        .iter()
        .flat_map(|dir| fs::read_dir(root.join(dir)).expect("a test folder"))
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.to_string_lossy().ends_with("_test.can"))
        .collect();
    files.sort();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let verdicts: Vec<(String, Result<bool, String>)> = std::thread::scope(|scope| {
        files
            .chunks(files.len().div_ceil(threads))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|path| {
                            let name = path.to_string_lossy().to_string();
                            let reference =
                                canon().arg("test").arg(path).output().expect("canon test");
                            let printed = String::from_utf8_lossy(&reference.stdout)
                                .lines()
                                .filter(|line| !line.starts_with("running "))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let want = format!(
                                "{}\nexit {}",
                                as_handed(path, printed.trim_end_matches('\n')),
                                reference.status.code().unwrap_or(-1)
                            );
                            let verdict = match canonc_answer(path, false, true) {
                                Ok(out) if out == want => Ok(true),
                                Ok(out) => Err(format!("prints {out:?}, not {want:?}")),
                                Err(e) if e.starts_with("canonc rejected it") => Ok(false),
                                Err(e) => Err(e),
                            };
                            (name, verdict)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|handle| handle.join().expect("a worker panicked"))
            .collect()
    });
    let wrong: Vec<String> = verdicts
        .iter()
        .filter_map(|(name, v)| v.as_ref().err().map(|e| format!("{name}: {e}")))
        .collect();
    assert!(
        wrong.is_empty(),
        "canonc accepts but miscompiles:\n{}",
        wrong.join("\n")
    );
    let accepted = verdicts.iter().filter(|(_, v)| v == &Ok(true)).count();
    assert!(
        accepted >= TEST_FILES_ACCEPTED,
        "canonc accepts {accepted} of {} test files, fewer than {TEST_FILES_ACCEPTED}",
        files.len()
    );
}

/// `canonc` also builds `Request => Response` handlers: each program under
/// `tests/canonc/http/` is served twice, by the reference (`canon run
/// --addr`) and by `canonc`'s module made a component, and one request must
/// get the same status, headers and body from both.
#[test]
fn canonc_serves_what_the_reference_serves() {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("tests/canonc/http");
    let mut handlers: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("tests/canonc/http exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("can"))
        .collect();
    handlers.sort();
    let mut disagreements = vec![];
    for (k, path) in handlers.iter().enumerate() {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let loaded = canon::loader::load_module(path).expect("load the handler");
        let whole = scratch(&format!("http-{name}.whole.can"));
        fs::write(&whole, canon::checker::reachable_source(&loaded))
            .expect("write the whole source");
        let out = common::canonc().run(&[whole.to_str().expect("utf-8 path")]);
        let component = core_of(out.stdout.as_bytes()).and_then(|core| {
            wit_component::ComponentEncoder::default()
                .validate(true)
                .module(&core)
                .and_then(|e| e.encode())
                .map_err(|e| format!("canonc's module is not a component: {e:?}"))
        });
        let component = match component {
            Ok(c) => c,
            Err(e) => {
                disagreements.push(format!("{name}: {e}"));
                continue;
            }
        };
        let wasm = scratch(&format!("http-{name}.wasm"));
        fs::write(&wasm, component).expect("write the component");
        let port = 38600 + 2 * k as u16;
        let reference = format!("127.0.0.1:{port}");
        let ours = format!("127.0.0.1:{}", port + 1);
        let mut servers = [
            canon()
                .arg("run")
                .arg(path)
                .args(["--addr", &reference])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("serve the reference"),
            Command::new(std::env::current_exe().expect("this test binary"))
                .args(["--exact", "serve_the_component_named_in_the_environment"])
                .env("CANONC_HANDLER", &wasm)
                .env("CANONC_ADDR", &ours)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("serve canonc's component"),
        ];
        let answers = [answer(&reference), answer(&ours)];
        for server in &mut servers {
            let _ = server.kill();
            let _ = server.wait();
        }
        if answers[0] != answers[1] {
            disagreements.push(format!(
                "{name}: the reference answers {:?}, canonc {:?}",
                answers[0], answers[1]
            ));
        }
    }
    assert!(
        disagreements.is_empty(),
        "canonc serves differently:\n{}",
        disagreements.join("\n")
    );
}

/// Every web app under `tests/canonc/web/` (`Unit => Init`, `Model =>
/// Html`, `Model * Msg => Model`), and the web apps of `examples/`, built
/// by both compilers: driven through `init`, then `update` with each
/// message, the two must render the same HTML at every step.
#[test]
fn canonc_renders_what_the_reference_renders() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut apps: Vec<PathBuf> = fs::read_dir(root.join("tests/canonc/web"))
        .expect("tests/canonc/web exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("can"))
        .collect();
    apps.sort();
    let mut disagreements = vec![];
    for path in &apps {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let copy = scratch(&format!("web-{name}/{name}.can"));
        fs::create_dir_all(copy.parent().unwrap()).expect("create the app folder");
        fs::copy(path, &copy).expect("copy the app");
        let built = copy.with_file_name(format!("build/{name}/{name}.wasm"));
        let messages = ["", "Increment", "Increment", "Decrement", "Rename", "Other"];
        disagreements.extend(renders_alike(&copy, &copy, &built, &messages));
    }
    let examples: [(&str, &str, &str, &[&str]); 3] = [
        (
            "markdown-web",
            "main.can",
            "markdown-web.wasm",
            &["", r#""guide""#, r#""intro""#, r#""nope""#, "Show:guide"],
        ),
        (
            "tic-tac-toe",
            "game.can",
            "tic-tac-toe.wasm",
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
            "web.can",
            "todo-fullstack.wasm",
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
    for (example, entry, wasm, messages) in examples {
        let copy = scratch(&format!("web/{example}"));
        let _ = fs::remove_dir_all(&copy);
        copied(&root.join("examples").join(example), &copy);
        let _ = fs::remove_dir_all(copy.join("build"));
        let built = copy.join("build").join(wasm);
        disagreements.extend(renders_alike(
            &copy,
            &copy.join("src").join(entry),
            &built,
            messages,
        ));
    }
    assert!(
        disagreements.is_empty(),
        "canonc renders differently:\n{}",
        disagreements.join("\n")
    );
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

/// Why the web app `entry` renders differently through canonc than through
/// the reference's `canon build` of `target`, which writes `built`; `None`
/// when every step renders the same.
fn renders_alike(target: &Path, entry: &Path, built: &Path, messages: &[&str]) -> Option<String> {
    let name = entry.display();
    let out = canon()
        .arg("build")
        .arg(target)
        .output()
        .expect("canon build");
    assert!(
        out.status.success(),
        "the reference rejects {name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reference = fs::read(built).expect("the reference's web module");
    let loaded = canon::loader::load_module(entry).expect("load the app");
    let whole = entry.with_extension("whole");
    fs::write(&whole, canon::checker::reachable_source(&loaded)).expect("write the whole source");
    let out = common::canonc().run(&[whole.to_str().expect("utf-8 path")]);
    let renders = [Ok(reference), core_of(out.stdout.as_bytes())]
        .map(|module| module.and_then(|bytes| rendered(&bytes, messages)));
    (renders[0] != renders[1]).then(|| {
        format!(
            "{name}: the reference renders {:?}, canonc {:?}",
            renders[0], renders[1]
        )
    })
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
    let start = std::time::Instant::now();
    let mut stream = loop {
        match std::net::TcpStream::connect(addr) {
            Ok(s) => break s,
            Err(_) if start.elapsed() < std::time::Duration::from_secs(20) => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            Err(e) => return Err(format!("{addr} never listened: {e}")),
        }
    };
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

/// The child half of `canonc_serves_what_the_reference_serves`: serves the
/// component the variable names. Nothing to do in an ordinary run.
#[test]
fn serve_the_component_named_in_the_environment() {
    let (Ok(path), Ok(addr)) = (
        std::env::var("CANONC_HANDLER"),
        std::env::var("CANONC_ADDR"),
    ) else {
        return;
    };
    let bytes = fs::read(path).expect("read the component");
    canon::runtime::serve_component(&bytes, addr.parse().expect("an address"), None);
}

/// `EnvironmentVariable` reads `wasi:cli/environment`'s `get-environment`
/// list: `canonc` lowers it itself, with no fallback to the reference.
#[test]
fn canonc_reads_environment_variables() {
    let mut dir = scratch("canonc-environment");
    fs::create_dir_all(&dir).expect("create the program's folder");
    dir.push("main.can");
    fs::write(
        &dir,
        "Environment * Stdout => Run {
    Environment -> EnvironmentVariable(\"CANONC_PROBE_SET\") -> (
        * None => Unit { \"unset\" -> Print(Stdout) }
        * Some<EnvironmentVariable> => Unit { EnvironmentVariable -> Print(Stdout) }
    )
    Environment -> EnvironmentVariable(\"CANONC_PROBE_UNSET\") -> (
        * None => Unit { \"unset\" -> Print(Stdout) }
        * Some<EnvironmentVariable> => Unit { EnvironmentVariable -> Print(Stdout) }
    )
    Ok()
}
",
    )
    .expect("write source");
    let loaded = canon::loader::load_module(&dir).expect("load");
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "canonc refused the program"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(["run", dir.to_str().expect("utf-8 path")])
        .env("CANONC_PROBE_SET", "found")
        .env_remove("CANONC_PROBE_UNSET")
        .env_remove("CANON_REFERENCE")
        .output()
        .expect("canon run");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "found\nunset\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

