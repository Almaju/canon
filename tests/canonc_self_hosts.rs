//! The bootstrap: `canonc` compiled by the reference compiler, reading
//! its own source.
//!
//! `canonc/src/main.can` is the only host boundary: it reads a file and
//! prints. Every other file is the compiler proper, whose `Source ->
//! Emitted` takes a program packed (`src/packed.rs`) and gives back the
//! module as hex, or a diagnostic.
//!
//! So the fixpoint is: run `canonc` over its own source, and the wasm it
//! emits is a compiler. Instantiate that, hand it the same source, and it
//! emits the same bytes. From there the reference compiler is a bootstrap
//! host, not a dependency: those bytes are the seed `canon` generates
//! code with (`src/codegen/canonc.rs`).

use std::process::Command;

fn decode(hex: &str) -> Vec<u8> {
    let hex = hex.trim();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex pair"))
        .collect()
}

/// Hand `source` to the `emitted` export of the compiler module
/// `compiler` and return the string it gives back. The compiler has no
/// loops — every walk over the input is a recursion — so it runs on a
/// thread with a deep stack.
fn second_stage(compiler: Vec<u8>, source: &str) -> String {
    let source = source.to_string();
    std::thread::Builder::new()
        .stack_size(96 * 1024 * 1024)
        .spawn(move || {
            let mut config = wasmtime::Config::new();
            config.max_wasm_stack(64 * 1024 * 1024);
            config.async_stack_size(66 * 1024 * 1024);
            let engine = wasmtime::Engine::new(&config).expect("engine");
            let module = wasmtime::Module::new(&engine, compiler)
                .expect("the module canonc emits for its own source should validate");
            let mut store = wasmtime::Store::new(&engine, ());
            // Compiling is pure: the effect imports trap if called.
            let mut linker = wasmtime::Linker::new(&engine);
            linker
                .define_unknown_imports_as_traps(&module)
                .expect("stub the effect imports");
            let instance = linker
                .instantiate(&mut store, &module)
                .expect("the self-compiled module should instantiate");
            let memory = instance
                .get_memory(&mut store, "memory")
                .expect("the self-compiled module should export its memory");
            // The source parked at the top of a 4 GiB memory, out of the
            // way of the arena the compiler bumps through from the bottom:
            // nothing is freed, so the whole compile has to fit below it.
            let pages = 65536;
            let have = memory.size(&store);
            memory
                .grow(&mut store, pages - have)
                .expect("grow the arena");
            let at = ((pages - 64) * 65536) as usize;
            memory
                .write(&mut store, at, source.as_bytes())
                .expect("write the source into the arena");
            let (ptr, len) = instance
                .get_typed_func::<(i32, i32), (i32, i32)>(&mut store, "emitted")
                .expect("`emitted` takes a string and gives one back")
                .call(&mut store, (at as u32 as i32, source.len() as i32))
                .expect("run the second stage");
            let mut out = vec![0u8; len as u32 as usize];
            memory
                .read(&store, ptr as u32 as usize, &mut out)
                .expect("read the emitted hex");
            String::from_utf8(out).expect("utf-8 hex")
        })
        .expect("spawn the second stage")
        .join()
        .expect("join the second stage")
}

#[test]
fn canonc_compiles_itself() {
    // What the compiler proper is, packed as it reads a program.
    let entry = std::path::Path::new("canonc/src/emitted.can");
    let loaded = canon::loader::load_module(entry).expect("load the compiler");
    let source = canon::packed::packed(&canon::checker::reachable(&loaded)).expect("packed");
    let mut path = std::env::temp_dir();
    path.push("canonc-self.packed");
    std::fs::write(&path, &source).expect("write the source");

    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .env("CANON_REFERENCE", "1")
        .args(["run", "canonc", path.to_str().expect("utf-8 path")])
        .output()
        .expect("canon run canonc");
    assert!(
        out.status.success(),
        "canon run canonc failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let first = String::from_utf8(out.stdout).expect("utf-8 stdout");
    let second = second_stage(decode(&first), &source);
    assert!(
        second == first.trim(),
        "the two stages should agree; the second gave {}",
        &second[..second.len().min(200)]
    );
    // That fixpoint is the seed `canon` compiles with.
    let seed = "src/codegen/canonc.wasm";
    if std::env::var_os("CANON_UPDATE_FIXTURES").is_some() {
        std::fs::write(seed, decode(&first)).expect("write the seed");
    }
    assert!(
        std::fs::read(seed).expect("read the seed") == decode(&first),
        "{seed} is not canonc compiled by itself: run `just update-fixtures`"
    );
}

/// `canon` generates code with that seed: every example is a program it
/// compiles, not one it hands back to the reference generator.
#[test]
fn canon_compiles_the_examples_with_canonc() {
    for entry in [
        "examples/args-echo/src/main.can",
        "examples/dice-roll/src/main.can",
        "examples/markdown-web/src/main.can",
        "examples/multifile/src/main.can",
        "examples/notes-api/src/main.can",
        "examples/tic-tac-toe/src/game.can",
        "examples/todo-fullstack/src/server.can",
        "examples/todo-fullstack/src/web.can",
    ] {
        let loaded = canon::loader::load_module(std::path::Path::new(entry)).expect("load");
        assert!(
            canon::codegen::canonc::generate(&loaded).is_some(),
            "canonc refused {entry}"
        );
    }
}

/// A program's every call is scanned for the WASI functions it reaches:
/// thousands of calls stay within canonc's memory.
#[test]
fn canon_compiles_a_program_of_many_calls_with_canonc() {
    let dir = std::env::temp_dir().join("canonc-many-calls");
    std::fs::create_dir_all(&dir).expect("create the folder");
    let entry = dir.join("main.can");
    let calls = "        then \"x\"\n".repeat(8_000);
    std::fs::write(
        &entry,
        format!("Run -> 0 ! Output\n  ! new Output\n    = old Output\n{calls}"),
    )
    .expect("write the program");
    let loaded = canon::loader::load_module(&entry).expect("load");
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "canonc refused a program of many calls"
    );
}

#[test]
fn canon_keeps_its_compiler_in_machine_code() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("kept-compiler");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    let entry = dir.join("main.can");
    let source = "Run -> 0 ! Output\n  ! new Output = old Output then \"kept\"\n";
    std::fs::write(&entry, source).expect("write source");
    let build = |install: &std::path::Path| {
        let built = Command::new(env!("CARGO_BIN_EXE_canon"))
            .arg("build")
            .arg(&entry)
            .env("CANON_INSTALL", install)
            .env("CANON_REFERENCE", "0")
            .output()
            .expect("canon build");
        assert!(built.status.success(), "{built:?}");
    };
    build(&dir.join("install"));
    let kept = std::fs::read_dir(dir.join("install/cache/modules")).expect("a cache");
    assert_eq!(
        kept.count(),
        1,
        "the compiler, for one version of the engine"
    );
    build(&dir.join("install"));
    // Nowhere to keep it: a slower start, not a refusal.
    build(&entry);
}
