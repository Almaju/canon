//! `canon:sandbox/command` — the one host interface `canon run` serves
//! beyond WASI (`packages/canon/sandbox/wit/sandbox.wit`). A program
//! hands over a `wasi:cli` command component as base64, compiled once,
//! then runs it as often as it likes. Each run is a fresh instance with
//! nothing of the host: no files, network or environment — only its
//! arguments, and a stdout captured for the caller. The limits are
//! Canon's, fixed: 256 MiB of memory, 4 MiB of output, five seconds, a
//! 64 MiB stack (a Canon command recurses where others loop). A trap,
//! the time running out or an output past its limit is the run's `Err`,
//! never the caller's.

use std::sync::OnceLock;
use std::time::Duration;

use wasmtime::component::{
    Component, ComponentType, Lift, Linker, Lower, Resource, ResourceTable, ResourceType,
};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, Trap};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{I32Exit, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use super::State;

const INTERFACE: &str = "canon:sandbox/command@0.1.0";
const MEMORY: usize = 256 << 20;
const STDOUT: usize = 4 << 20;
const STACK: usize = 64 << 20;
/// The epoch ticks every `TICK`; a run may last `DEADLINE` ticks.
const TICK: Duration = Duration::from_millis(10);
const DEADLINE: u64 = 500;

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
struct Output {
    #[component(name = "exit-code")]
    exit_code: i32,
    stdout: String,
}

/// One run's store: its WASI context and the limit on its memory.
struct Sandboxed {
    ctx: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
}

impl WasiView for Sandboxed {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

pub(super) fn add_to_linker(linker: &mut Linker<State>) -> wasmtime::Result<()> {
    let mut command = linker.instance(INTERFACE)?;
    command.resource(
        "component",
        ResourceType::host::<Component>(),
        |mut store, rep| {
            store
                .data_mut()
                .table
                .delete(Resource::<Component>::new_own(rep))?;
            Ok(())
        },
    )?;
    command.func_wrap(
        "[static]component.compiled",
        |mut store, (wasm,): (String,)| {
            let compiled = match compile(&wasm) {
                Ok(component) => Ok(store.data_mut().table.push(component)?),
                Err(message) => Err(message),
            };
            Ok((compiled,))
        },
    )?;
    command.func_wrap_async(
        "[method]component.ran",
        |store, (component, args): (Resource<Component>, Vec<String>)| {
            Box::new(async move {
                let component = store.data().table.get(&component)?.clone();
                Ok((run(component, args).await,))
            })
        },
    )?;
    Ok(())
}

fn compile(base64: &str) -> Result<Component, String> {
    let bytes = decode_base64(base64).ok_or("not base64")?;
    Component::from_binary(engine(), &bytes).map_err(|e| format!("not a component: {e}"))
}

async fn run(component: Component, args: Vec<String>) -> Result<Output, String> {
    let stdout = MemoryOutputPipe::new(STDOUT);
    let ctx = WasiCtxBuilder::new()
        .args(&args)
        .stdout(stdout.clone())
        .build();
    let mut store = Store::new(
        engine(),
        Sandboxed {
            ctx,
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new().memory_size(MEMORY).build(),
        },
    );
    store.limiter(|sandboxed| &mut sandboxed.limits);
    store.set_epoch_deadline(DEADLINE);
    let outcome = match run_export(&component) {
        Some(name) if name.starts_with("wasi:cli/run@0.3") => {
            run_p3(&mut store, &component, &name).await
        }
        Some(_) => run_p2(&mut store, &component).await,
        None => return Err("not a command: it exports no `wasi:cli/run`".to_string()),
    };
    let exit_code = match outcome {
        Ok(Ok(())) => 0,
        Ok(Err(())) => 1,
        Err(err) => match err.downcast::<I32Exit>() {
            Ok(exit) => exit.0,
            Err(err) => match err.downcast_ref::<Trap>() {
                Some(Trap::Interrupt) => {
                    return Err("out of time: a run may last five seconds".to_string());
                }
                Some(trap) => return Err(trap.to_string()),
                None => return Err(err.to_string()),
            },
        },
    };
    Ok(Output {
        exit_code,
        stdout: String::from_utf8_lossy(&stdout.contents()).into_owned(),
    })
}

/// The `wasi:cli/run` interface `component` exports, at whichever
/// version.
fn run_export(component: &Component) -> Option<String> {
    component
        .component_type()
        .exports(engine())
        .map(|(name, _)| name.to_string())
        .find(|name| name.starts_with("wasi:cli/run@"))
}

async fn run_p3(
    store: &mut Store<Sandboxed>,
    component: &Component,
    export: &str,
) -> wasmtime::Result<Result<(), ()>> {
    let instance = linker().instantiate_async(&mut *store, component).await?;
    let interface = instance
        .get_export_index(&mut *store, None, export)
        .ok_or_else(|| wasmtime::Error::msg("missing `wasi:cli/run`"))?;
    let run = instance
        .get_export_index(&mut *store, Some(&interface), "run")
        .ok_or_else(|| wasmtime::Error::msg("missing `wasi:cli/run.run`"))?;
    let run: wasmtime::component::TypedFunc<(), (Result<(), ()>,)> =
        instance.get_typed_func(&mut *store, run)?;
    store
        .run_concurrent(async move |store| run.call_concurrent(store, ()).await)
        .await
        .and_then(|inner| inner)
        .map(|(result,)| result)
}

async fn run_p2(
    store: &mut Store<Sandboxed>,
    component: &Component,
) -> wasmtime::Result<Result<(), ()>> {
    let command =
        wasmtime_wasi::p2::bindings::Command::instantiate_async(&mut *store, component, linker())
            .await?;
    command.wasi_cli_run().call_run(&mut *store).await
}

/// The engine every sandboxed run shares, with the epoch that ends a
/// run ticking on a thread of its own.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config.max_wasm_stack(STACK);
        config.async_stack_size(STACK + (2 << 20));
        config.epoch_interruption(true);
        let engine = Engine::new(&config).expect("the sandbox's engine configures");
        let ticking = engine.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(TICK);
            ticking.increment_epoch();
        });
        engine
    })
}

fn linker() -> &'static Linker<Sandboxed> {
    static LINKER: OnceLock<Linker<Sandboxed>> = OnceLock::new();
    LINKER.get_or_init(|| {
        let mut linker = Linker::new(engine());
        wasmtime_wasi::p3::add_to_linker(&mut linker).expect("WASI 0.3 links");
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).expect("WASI 0.2 links");
        linker
    })
}

/// Standard base64, padded or not; whitespace is skipped. `None` for
/// any other byte.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        bits = (bits << 6 | u32::from(value)) & 0xffff;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    Some(bytes)
}
