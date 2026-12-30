//! `canonc`, the compiler written in Canon (`canonc/src`), as `canon` asks
//! it. `canonc.wasm` beside this file is that compiler compiled by itself:
//! the fixpoint `tests/canonc_self_hosts.rs` checks it against, regenerated
//! by `just update-fixtures` when `canonc/src` changes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::LazyLock;
use wasmtime::{Engine, Module};

const SEED: &[u8] = include_bytes!("canonc.wasm");

/// What the seed answers `source` in `phase` (`canonc/src/feedback.can`):
/// in `emitted`, a packed program, the module as hex or a diagnostic.
/// `canonc` recurses where a Rust program would loop, so it runs on a thread
/// with a deep stack.
pub fn said(phase: &str, source: String) -> Option<String> {
    let handed = phase.to_string() + &source;
    let phase = phase.len();
    std::thread::Builder::new()
        .stack_size(96 * 1024 * 1024)
        .spawn(move || {
            let (engine, module) = READY.as_ref()?;
            let mut store = wasmtime::Store::new(engine, ());
            // Compiling is pure: the effect imports trap if called.
            let mut linker = wasmtime::Linker::new(engine);
            linker.define_unknown_imports_as_traps(module).ok()?;
            let instance = linker.instantiate(&mut store, module).ok()?;
            let memory = instance.get_memory(&mut store, "memory")?;
            // The source parked at the end of the memory, out of the way of
            // the arena the compiler bumps through from the bottom. A page
            // short of 4 GiB: the size of a full memory is 0 in 32 bits,
            // where each allocation would ask it to grow.
            let have = memory.size(&store);
            memory.grow(&mut store, 65535 - have).ok()?;
            let at = memory.data_size(&store) - handed.len();
            memory.write(&mut store, at, handed.as_bytes()).ok()?;
            let [at, len, phase] = [at, handed.len(), phase].map(|n| n as u32 as i32);
            let (ptr, len) = instance
                .get_typed_func::<(i32, i32, i32, i32), (i32, i32)>(&mut store, "feedback")
                .ok()?
                .call(&mut store, (at, phase, at + phase, len - phase))
                .ok()?;
            let mut out = vec![0u8; len as u32 as usize];
            memory.read(&store, ptr as u32 as usize, &mut out).ok()?;
            String::from_utf8(out).ok()
        })
        .ok()?
        .join()
        .ok()?
}

/// What `ask` gives of each of `asked`, several at the same time.
pub(crate) fn at_once<T: Sync, A: Send>(asked: &[T], ask: impl Fn(&T) -> A + Sync) -> Vec<A> {
    let next = AtomicUsize::new(0);
    let run = || {
        let nths = std::iter::repeat_with(|| next.fetch_add(1, Relaxed));
        let nths = nths.take_while(|nth| *nth < asked.len());
        nths.map(|nth| (nth, ask(&asked[nth]))).collect::<Vec<_>>()
    };
    let readers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut answers = std::thread::scope(|scope| {
        let runs = (0..readers.min(asked.len())).map(|_| scope.spawn(run));
        let runs: Vec<_> = runs.collect();
        let each = runs.into_iter().flat_map(|run| run.join().unwrap());
        each.collect::<Vec<_>>()
    });
    answers.sort_by_key(|(nth, _)| *nth);
    answers.into_iter().map(|(_, answer)| answer).collect()
}

/// What `canonc` answers `question` in `phase`. The laws of some take it half
/// a minute, so what it answers is kept beside its machine code.
pub(crate) fn kept(phase: &str, question: String) -> Option<String> {
    static BY: LazyLock<u64> = LazyLock::new(|| {
        let mut hasher = DefaultHasher::new();
        SEED.hash(&mut hasher);
        hasher.finish()
    });
    let folder = crate::deps::home().ok()?.join("cache").join(phase);
    let kept = folder.join(crate::reading::key(&format!("{}{question}", *BY)));
    if let Ok(answer) = std::fs::read_to_string(&kept) {
        return Some(answer);
    }
    let answer = said(phase, question)?;
    if std::fs::read_dir(&folder).is_ok_and(|kept| kept.count() > 4096) {
        let _ = std::fs::remove_dir_all(&folder);
    }
    // Written aside, so that another `canon` reads a whole answer.
    let aside = kept.with_extension(std::process::id().to_string());
    let _ = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&aside, &answer))
        .and_then(|()| std::fs::rename(&aside, &kept));
    Some(answer)
}

/// The seed in machine code, for every program a process checks.
static READY: LazyLock<Option<(Engine, Module)>> = LazyLock::new(|| {
    let mut config = wasmtime::Config::new();
    config.max_wasm_stack(64 * 1024 * 1024);
    config.async_stack_size(66 * 1024 * 1024);
    config.cache(cache());
    let engine = Engine::new(&config).ok()?;
    let module = Module::new(&engine, SEED).ok()?;
    Some((engine, module))
});

/// Where the seed is kept in machine code, so that only the first run pays
/// for it.
fn cache() -> Option<wasmtime::Cache> {
    let mut kept = wasmtime::CacheConfig::new();
    kept.with_directory(crate::deps::home().ok()?.join("cache"));
    wasmtime::Cache::new(kept).ok()
}
