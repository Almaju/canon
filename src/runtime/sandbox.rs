//! `canon:sandbox/command` — the one host interface `canon run` serves
//! beyond WASI (`packages/canon/sandbox/wit/sandbox.wit`). A program
//! hands over a `wasi:cli` command component as base64, compiled once,
//! then runs it as often as it likes, or calls a function a library
//! component exports, its arguments and its result as JSON (`json`).
//! Each run or call is a fresh instance with nothing of the host but
//! outgoing HTTP: no files, sockets or environment — only its
//! arguments, and a stdout captured for the caller. The limits are
//! Canon's, fixed: 256 MiB of memory, 4 MiB of output, thirty seconds,
//! a 64 MiB stack (a Canon command recurses where others loop). A trap,
//! the time or the memory running out, or an output past its limit is
//! the run's `Err`, never the caller's.

mod json;

use std::sync::OnceLock;
use std::time::Duration;

use wasmtime::component::types::ComponentItem;
use wasmtime::component::{
    Component, ComponentType, Lift, Linker, Lower, Resource, ResourceTable, ResourceType, Val,
};
use wasmtime::{Config, Engine, Store, Trap};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{I32Exit, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wasmtime_wasi_http::{WasiHttpCtx, WasiHttpCtxView, WasiHttpView};

use super::{CanonHttpHooks, Heap, State};

const INTERFACE: &str = "canon:sandbox/command@0.1.0";
const MEMORY: usize = 256 << 20;
const STDOUT: usize = 4 << 20;
const STACK: usize = 64 << 20;
/// The epoch ticks every `TICK`; a run may last `DEADLINE` ticks.
const TICK: Duration = Duration::from_millis(10);
const DEADLINE: u64 = 3000;

#[derive(ComponentType, Lift, Lower)]
#[component(record)]
struct Output {
    #[component(name = "exit-code")]
    exit_code: i32,
    stdout: String,
}

/// One run's store: its WASI and HTTP contexts and the limit on its
/// memory.
struct Sandboxed {
    ctx: WasiCtx,
    table: ResourceTable,
    http: WasiHttpCtx,
    hooks: CanonHttpHooks,
    heap: Heap,
}

impl WasiView for Sandboxed {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

impl WasiHttpView for Sandboxed {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView {
            ctx: &mut self.http,
            table: &mut self.table,
            hooks: &mut self.hooks,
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
    command.func_wrap_async(
        "[method]component.called",
        |store, (component, function, arguments): (Resource<Component>, String, String)| {
            Box::new(async move {
                let component = store.data().table.get(&component)?.clone();
                Ok((call(component, function, arguments).await,))
            })
        },
    )?;
    Ok(())
}

fn compile(base64: &str) -> Result<Component, String> {
    let bytes = decode_base64(base64).ok_or("not base64")?;
    Component::from_binary(engine(), &bytes).map_err(|e| format!("not a component: {e}"))
}

/// A fresh store for one run or call, its stdout `stdout`.
fn sandboxed(args: &[String], stdout: &MemoryOutputPipe) -> Store<Sandboxed> {
    let ctx = WasiCtxBuilder::new()
        .args(args)
        .stdout(stdout.clone())
        .build();
    let mut store = Store::new(
        engine(),
        Sandboxed {
            ctx,
            table: ResourceTable::new(),
            http: WasiHttpCtx::new(),
            hooks: CanonHttpHooks,
            heap: Heap {
                limit: Some(MEMORY),
            },
        },
    );
    store.limiter(|sandboxed| &mut sandboxed.heap);
    store.set_epoch_deadline(DEADLINE);
    store
}

/// What ended a run or call early, in the caller's words.
fn failure(err: wasmtime::Error) -> String {
    match err.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => "out of time: a run may last thirty seconds".to_string(),
        Some(trap) => trap.to_string(),
        None => err.root_cause().to_string(),
    }
}

async fn call(component: Component, function: String, arguments: String) -> Result<String, String> {
    let interface = exporter(&component, &function)?;
    let mut store = sandboxed(&[], &MemoryOutputPipe::new(STDOUT));
    let instance = linker()
        .instantiate_async(&mut store, &component)
        .await
        .map_err(failure)?;
    let interface = interface.and_then(|name| instance.get_export_index(&mut store, None, &name));
    let func = instance
        .get_export_index(&mut store, interface.as_ref(), &function)
        .and_then(|index| instance.get_func(&mut store, index))
        .ok_or_else(|| format!("no function `{function}`"))?;
    let ty = func.ty(&store);
    let params = match json::parse(&arguments)? {
        json::Json::Array(items) if items.len() == ty.params().len() => items
            .iter()
            .zip(ty.params())
            .map(|(item, (name, ty))| {
                json::value(item, &ty).map_err(|why| format!("argument `{name}`: {why}"))
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => {
            return Err(format!(
                "`{function}` takes an array of {} argument(s)",
                ty.params().len()
            ))
        }
    };
    let mut results = vec![Val::Bool(false); ty.results().len()];
    func.call_async(&mut store, &params, &mut results)
        .await
        .map_err(failure)?;
    match results.as_slice() {
        [] => Ok("null".to_string()),
        [result] => json::text(result),
        _ => json::text(&Val::Tuple(results)),
    }
}

/// The exported interface whose function `function` is, `None` for one
/// the component exports at its root; an error unless exactly one
/// export has that name.
fn exporter(component: &Component, function: &str) -> Result<Option<String>, String> {
    let mut found = Vec::new();
    for (name, item) in component.component_type().exports(engine()) {
        match item.ty {
            ComponentItem::ComponentFunc(_) if name == function => found.push(None),
            ComponentItem::ComponentInstance(instance)
                if instance.exports(engine()).any(|(inner, item)| {
                    inner == function && matches!(item.ty, ComponentItem::ComponentFunc(_))
                }) =>
            {
                found.push(Some(name.to_string()))
            }
            _ => {}
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!(
            "no function `{function}`: the component exports none by that name"
        )),
        _ => Err(format!(
            "`{function}` is ambiguous: several interfaces export it"
        )),
    }
}

async fn run(component: Component, args: Vec<String>) -> Result<Output, String> {
    let stdout = MemoryOutputPipe::new(STDOUT);
    let mut store = sandboxed(&args, &stdout);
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
            Err(err) => return Err(failure(err)),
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
        wasmtime_wasi_http::p3::add_to_linker(&mut linker).expect("WASI HTTP links");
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
