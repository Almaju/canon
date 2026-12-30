//! Pins the contract between the compiler and the docs playground's
//! browser host (`docs/assets/canon-play.js`).
//!
//! The playground runs a compiled program by instantiating the
//! component's core modules directly — the browser has no component
//! runtime, so the host stands in for the canonical-ABI wrapper. That
//! only works while the emitted component keeps the shape the host
//! expects, and while it imports nothing the host hasn't implemented.
//! Both are checked here, because neither is visible from the JS side
//! until the page is already broken.
//!
//! A failure here is not necessarily a codegen bug: it means
//! `canon-play.js` needs to learn about whatever changed.

use canon::{checker, codegen, loader, written};
use std::collections::BTreeSet;
use std::path::Path;
use wasmparser::{Imports, Parser, Payload};

/// Every core-level import `canon-play.js` implements. Anything outside
/// this set reaches the host's fallback stub, which throws in the
/// reader's face instead of running.
const HOSTED: &[&str] = &[
    "room.heap",
    "room.memory",
    "$root.[subtask-cancel]",
    "$root.[subtask-drop]",
    "$root.[waitable-join]",
    "$root.[waitable-set-drop]",
    "$root.[waitable-set-new]",
    "$root.[waitable-set-wait]",
    "[export]wasi:cli/run@0.3.3.[task-return]run",
    "wasi:cli/environment@0.3.3.get-arguments",
    "wasi:cli/environment@0.3.3.get-environment",
    "wasi:cli/environment@0.3.3.get-initial-cwd",
    "wasi:cli/exit@0.3.3.exit-with-code",
    "wasi:cli/stdin@0.3.3.[future-drop-readable-1]read-via-stream",
    "wasi:cli/stdin@0.3.3.[stream-drop-readable-0]read-via-stream",
    "wasi:cli/stdin@0.3.3.[async-lower][stream-read-0]read-via-stream",
    "wasi:cli/stdin@0.3.3.read-via-stream",
    "wasi:cli/stderr@0.3.3.[future-drop-readable-1]write-via-stream",
    "wasi:cli/stderr@0.3.3.[async-lower][future-read-1]write-via-stream",
    "wasi:cli/stderr@0.3.3.[stream-drop-writable-0]write-via-stream",
    "wasi:cli/stderr@0.3.3.[stream-new-0]write-via-stream",
    "wasi:cli/stderr@0.3.3.[async-lower][stream-write-0]write-via-stream",
    "wasi:cli/stderr@0.3.3.write-via-stream",
    "wasi:cli/stdout@0.3.3.[future-drop-readable-1]write-via-stream",
    "wasi:cli/stdout@0.3.3.[async-lower][future-read-1]write-via-stream",
    "wasi:cli/stdout@0.3.3.[stream-drop-writable-0]write-via-stream",
    "wasi:cli/stdout@0.3.3.[stream-new-0]write-via-stream",
    "wasi:cli/stdout@0.3.3.[async-lower][stream-write-0]write-via-stream",
    "wasi:cli/stdout@0.3.3.write-via-stream",
];

/// Format then compile — the playground's own path, so these sources
/// stay readable here instead of being pre-canonicalised by hand.
fn compile(source: &str) -> Vec<u8> {
    let canonical = written::format(source).expect("format failed");
    let loaded = loader::load_text(Path::new("playground.can"), &canonical).expect("load failed");
    let errors = checker::check_loaded(&loaded);
    assert!(
        errors.is_empty(),
        "checker rejected the program: {errors:?}"
    );
    let built = codegen::generate(&loaded, "").expect("canonc compiles it");
    built.bytes
}

/// The nested core modules, in the order the component declares them —
/// the same walk `coreModules` does in canon-play.js.
fn core_modules(component: &[u8]) -> Vec<&[u8]> {
    let mut mods = Vec::new();
    for payload in Parser::new(0).parse_all(component) {
        if let Payload::ModuleSection {
            unchecked_range, ..
        } = payload.expect("malformed component")
        {
            mods.push(&component[unchecked_range.start as usize..unchecked_range.end as usize]);
        }
    }
    mods
}

fn imports(module: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for payload in Parser::new(0).parse_all(module) {
        if let Payload::ImportSection(reader) = payload.expect("malformed core module") {
            for group in reader {
                // Codegen emits one entry per import; the compact
                // encodings are a wasmparser-side possibility we never
                // produce, and the host's flattening assumes as much.
                let Imports::Single(_, import) = group.expect("malformed import") else {
                    panic!("compact import encoding: canon-play.js flattens imports itself");
                };
                out.push((import.module.to_string(), import.name.to_string()));
            }
        }
    }
    out
}

fn exports(module: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for payload in Parser::new(0).parse_all(module) {
        if let Payload::ExportSection(reader) = payload.expect("malformed core module") {
            for export in reader {
                out.push(export.expect("malformed export").name.to_string());
            }
        }
    }
    out
}

/// The program: the second core module, after the room that holds its memory.
fn program_module(component: &[u8]) -> &[u8] {
    let modules = core_modules(component);
    assert_eq!(modules.len(), 2);
    modules[1]
}

#[test]
fn the_program_works_in_the_memory_of_a_room() {
    let component = compile(
        r#"Run -> Nothing ! Output
  ! new Output = old Output then "hi"
"#,
    );
    let room = core_modules(&component)[0];
    assert_eq!(exports(room), ["memory", "heap", "cabi_realloc"]);
    assert!(imports(room).is_empty());
    let program = program_module(&component);
    assert!(exports(program).contains(&"[async-lift]wasi:cli/run@0.3.3#run".to_string()));
}

/// Every import has to be one the browser host answers.
#[test]
fn program_imports_stay_within_the_browser_host() {
    let hosted: BTreeSet<&str> = HOSTED.iter().copied().collect();
    // Four programs: the first prints and nothing else, the second
    // also reaches for arguments (`Environment -> Args`) and the exit code
    // (`Exited`). The third encodes a float, the one thing JSON still
    // needs a host for. The fourth writes to stderr (`Eprint`).
    let sources = [
        r#"Run -> Nothing ! Output
  ! new Output = old Output then "hi"
"#,
        r"Run -> Nothing ! Environment & Exit & Output
  ! Exited(0)
  ! new Output = old Output then Length(Args(Environment))
",
        r"Run -> Nothing ! Output
  ! new Output = old Output then Encoded(1.5)
",
        r#"Run -> Nothing ! Errors
  ! new Errors = old Errors then "oops"
"#,
    ];
    for source in sources {
        let component = compile(source);
        let program = program_module(&component);
        for (module, name) in imports(program) {
            let full = format!("{module}.{name}");
            assert!(
                hosted.contains(full.as_str()),
                "{full} is imported but docs/assets/canon-play.js does not implement it",
            );
        }
    }
}
