//! WASM runtime — embeds wasmtime and runs the compiled component.
//!
//! Targets the **Component Model** with **WASI Preview 3**. Components produced
//! by `codegen::generate` must export `wasi:cli/run.run` as an async function.
//!
//! All WASI capabilities (clocks, random, filesystem, sockets, …) are wired up
//! through wasmtime's own host implementations via `wasmtime_wasi::p3`.
//!
//! Output is reached natively through `wasi:cli/stdout` (the codegen
//! emits the canonical-ABI stream sequence around `write-via-stream`).
//! Beyond WASI, only `canon:sandbox` is linked (`sandbox`): string
//! processing, float formatting and JSON are pure Canon in `canon`.

mod sandbox;

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use wasmtime::component::{Component, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store};

use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wasmtime_wasi_http::p3::bindings::http::types::ErrorCode;
use wasmtime_wasi_http::{WasiHttpCtx, WasiHttpCtxView, WasiHttpHooks, WasiHttpView};

/// Per-store state — owns the WASI context and the component resource
/// table, plus the WASI HTTP context for `wasi:http/handler` exports.
///
/// The HTTP fields are always allocated even when we're driving a
/// `wasi:cli/command` (so the existing `run_component` path keeps
/// working). `WasiHttpCtx` is cheap; the only real cost is the
/// per-component-instance `add_to_linker` registration of
/// `wasi:http/{types,client}`, which is harmless for guests that don't
/// import them.
struct State {
    ctx: WasiCtx,
    table: ResourceTable,
    http: WasiHttpCtx,
    http_hooks: CanonHttpHooks,
    heap: Heap,
}

/// The limit on a store's memory, and the one error for passing it:
/// a heap that cannot grow is "out of memory", not the out-of-bounds
/// access the failed growth would otherwise end in. Without a `limit`,
/// the ceiling is what wasm32 can address, 4 GiB.
struct Heap {
    limit: Option<usize>,
}

impl wasmtime::ResourceLimiter for Heap {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        match self.limit.or(maximum) {
            Some(limit) if desired > limit => {
                wasmtime::bail!(
                    "out of memory: the heap would grow past {} MiB",
                    limit >> 20
                )
            }
            _ => Ok(true),
        }
    }

    fn memory_grow_failed(&mut self, _error: wasmtime::Error) -> wasmtime::Result<()> {
        wasmtime::bail!("out of memory: the heap would grow past 4096 MiB")
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(maximum.is_none_or(|max| desired <= max))
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

impl WasiHttpView for State {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView {
            ctx: &mut self.http,
            table: &mut self.table,
            hooks: &mut self.http_hooks,
        }
    }
}

/// Canon's `WasiHttpHooks`: the crate's defaults — a guest's
/// `wasi:http/client.send` goes out through `default_send_request`.
struct CanonHttpHooks;

impl WasiHttpHooks for CanonHttpHooks {}

impl State {
    fn new(ctx: WasiCtx) -> Self {
        Self {
            ctx,
            table: ResourceTable::new(),
            http: WasiHttpCtx::new(),
            http_hooks: CanonHttpHooks,
            heap: Heap { limit: None },
        }
    }
}

/// Runs a WASM Component Model component using WASI Preview 3.
///
/// `bytes` must be a valid component produced by `codegen::generate`. It must
/// export `wasi:cli/run.run`. `args` are forwarded as the program's arguments.
pub fn run_component(bytes: &[u8], args: &[&str]) {
    // An async-lifted `wasi:cli/run` is only callable through wasmtime's
    // async API, hence tokio.
    let runtime = build_tokio_runtime();

    let code = runtime.block_on(async move {
        let (engine, linker) = match build_engine_and_linker() {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("error: {err:?}");
                return 1;
            }
        };
        match run_cli_component(&engine, &linker, bytes, args).await {
            Ok(code) => code,
            Err(err) => {
                eprintln!("error: {err:?}");
                1
            }
        }
    });
    // Exit code 0 falls through so callers finish normally; any non-zero
    // status terminates the process, mirroring the guest's request.
    if code != 0 {
        std::process::exit(code);
    }
}

/// Run many CLI components on a single shared engine + linker + tokio
/// runtime, in order. Each component gets a fresh `Store` (its own WASI
/// context) but reuses the compiled host `Linker` and the `Engine`'s
/// code cache, so N components pay the fixed runtime/engine/linker setup
/// once instead of N times. This is what backs `canon test <dir>`:
/// running every `*_test.can` file in one process rather than spawning a
/// subprocess per file.
///
/// Each element is `(header, bytes)` — `header` is printed (and flushed)
/// before the component runs so its guest output appears underneath.
/// Returns the number of components that finished with a non-zero exit
/// code (a guest `exit-with-code(n)`, a `wasi:cli/run` error result, or
/// a trap).
pub fn run_components(components: &[Vec<u8>]) -> usize {
    let runtime = build_tokio_runtime();
    runtime.block_on(async move {
        let (engine, linker) = match build_engine_and_linker() {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("error: {err:?}");
                return components.len();
            }
        };

        let mut failures = 0;
        for bytes in components {
            let code = match run_cli_component(&engine, &linker, bytes, &[]).await {
                Ok(code) => code,
                Err(err) => {
                    eprintln!("error: {err:?}");
                    1
                }
            };
            if code != 0 {
                failures += 1;
            }
        }
        failures
    })
}

/// The multi-thread tokio runtime both run paths need — async-lifted
/// exports are only callable through the async API.
fn build_tokio_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| {
            eprintln!("error: could not start tokio runtime: {e}");
            std::process::exit(1);
        })
}

/// Build the shared `Engine` and its populated `Linker` together. Held
/// once per process and reused across every component in a batch.
fn build_engine_and_linker() -> wasmtime::Result<(Engine, Linker<State>)> {
    let engine = build_engine()?;
    let linker = build_linker(&engine)?;
    Ok((engine, linker))
}

/// Instantiate `bytes` on the shared engine/linker and drive
/// `wasi:cli/run.run`, returning a process-style exit code: `0` on a
/// clean run, `n` when the guest requested `exit-with-code(n)`, and `1`
/// when `run` returned its error result. Instantiation and non-exit
/// traps propagate as `Err`.
///
/// Instantiating via the linker directly and driving `run` ourselves
/// mirrors what the bindgen-generated `Command` does internally (it
/// keeps its inner `Instance` private).
async fn run_cli_component(
    engine: &Engine,
    linker: &Linker<State>,
    bytes: &[u8],
    args: &[&str],
) -> wasmtime::Result<i32> {
    let mut store = Store::new(engine, build_state(args));
    store.limiter(|state| &mut state.heap);
    let component = Component::new(engine, bytes)
        .map_err(|e| wasmtime::Error::msg(format!("invalid wasm component: {e:?}")))?;

    let instance = linker.instantiate_async(&mut store, &component).await?;

    // Look up `wasi:cli/run.run` and call it as an async function
    // returning `result<_, _>`.
    let run_iface_idx = instance
        .get_export_index(&mut store, None, WASI_CLI_RUN)
        .ok_or_else(|| wasmtime::Error::msg(format!("missing {WASI_CLI_RUN} export")))?;
    let run_fn_idx = instance
        .get_export_index(&mut store, Some(&run_iface_idx), "run")
        .ok_or_else(|| wasmtime::Error::msg("missing wasi:cli/run.run export"))?;
    let run_func: wasmtime::component::TypedFunc<(), (Result<(), ()>,)> =
        instance.get_typed_func(&mut store, run_fn_idx)?;

    // A guest `wasi:cli/exit#exit(-with-code)` call surfaces as an
    // `I32Exit` trap during the call — that's a normal termination
    // request, not an error, so map it to its code instead of
    // propagating. `and_then` collapses the run-concurrent Result and the
    // inner call Result into one layer so either can carry the trap.
    let outcome = store
        .run_concurrent(async move |store| run_func.call_concurrent(store, ()).await)
        .await
        .and_then(|inner| inner);
    match outcome {
        Ok((Ok(()),)) => Ok(0),
        Ok((Err(()),)) => Ok(1),
        Err(err) => match err.downcast::<wasmtime_wasi::I32Exit>() {
            Ok(exit) => Ok(exit.0),
            Err(err) => Err(err),
        },
    }
}

/// Calls function `func` of the interface `interface` a library's
/// component exports, with `args`, returning its result — how a host
/// that is not Canon uses the library (the tests drive it here).
pub fn call_export(
    bytes: &[u8],
    interface: &str,
    func: &str,
    args: &[wasmtime::component::Val],
) -> wasmtime::Result<Option<wasmtime::component::Val>> {
    build_tokio_runtime().block_on(async move {
        let (engine, linker) = build_engine_and_linker()?;
        let mut store = Store::new(&engine, build_state(&[]));
        let component = Component::new(&engine, bytes)?;
        let instance = linker.instantiate_async(&mut store, &component).await?;
        let iface = instance
            .get_export_index(&mut store, None, interface)
            .ok_or_else(|| wasmtime::Error::msg(format!("missing {interface} export")))?;
        let index = instance
            .get_export_index(&mut store, Some(&iface), func)
            .ok_or_else(|| wasmtime::Error::msg(format!("missing {func} export")))?;
        let func = instance
            .get_func(&mut store, index)
            .ok_or_else(|| wasmtime::Error::msg("not a function"))?;
        let args = args.to_vec();
        let results = store
            .run_concurrent(async move |store| {
                let mut results = vec![wasmtime::component::Val::Bool(false); 1];
                func.call_concurrent(store, &args, &mut results).await?;
                Ok::<_, wasmtime::Error>(results)
            })
            .await??;
        Ok(results.into_iter().next())
    })
}

/// The component-export path for `wasi:cli/run`. Must match what codegen
/// exports (`component::WASI_CLI_RUN`).
const WASI_CLI_RUN: &str = "wasi:cli/run@0.3.3";

/// Builds the shared `wasmtime::Engine` for both `run` and `serve` paths,
/// on wasmtime's default features — the ones every WASI 0.3 host runs, so
/// what passes here runs under stock `wasmtime run`/`wasmtime serve`.
fn build_engine() -> wasmtime::Result<Engine> {
    let mut config = Config::new();
    // Canon has no loops, so walking a long input is walking a deep
    // recursion — a tokenizer descends once per token and builds its
    // result on the way back. wasmtime's default stack runs out a few
    // thousand frames in, which is a modest source file. Sixty-four
    // megabytes is what a compiler-shaped program needs, and it costs
    // nothing until it is used.
    config.max_wasm_stack(64 * 1024 * 1024);
    config.async_stack_size(66 * 1024 * 1024);
    Engine::new(&config)
}

/// Builds a `Linker<State>` populated with every host interface a
/// compiled Canon component might import.
///
/// Shared between `run_component` (command-style guests) and
/// `serve_component` (`wasi:http/service`-style guests). The list is
/// idempotent — registering `wasi:http/{types,client}` on a `wasi:cli`
/// command is harmless because the command imports none of those
/// interfaces; the validator only checks imports the component
/// *actually* references.
fn build_linker(engine: &Engine) -> wasmtime::Result<Linker<State>> {
    let mut linker: Linker<State> = Linker::new(engine);

    // Wire up all WASI P3 imports (cli, clocks, filesystem, sockets,
    // random), `wasi:cli/exit#exit-with-code` among them.
    wasmtime_wasi::p3::add_to_linker(&mut linker)?;
    // WASI 0.2 too: a component a package ships (`codegen::generate`) may be
    // built against it, as Rust's `wasm32-wasip2` target is.
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;

    // WASI HTTP P3 — imported `types` and `client` interfaces. The matching
    // export (`handler`) is consumed via `Service::instantiate_async` in
    // `serve_component_async`; for `run_component` the guest never
    // imports these and the registration is a no-op.
    wasmtime_wasi_http::p3::add_to_linker(&mut linker)?;

    // `canon:sandbox/command`, for a program that runs other
    // components (`canon/sandbox`): the one interface beyond WASI.
    sandbox::add_to_linker(&mut linker)?;

    Ok(linker)
}

/// Builds a fresh `State` (WASI context + resource table + HTTP context)
/// for one component instantiation.
///
/// `args` becomes the program's `argv` when non-empty; stdio, env, and
/// network access are inherited from the host process so users see
/// printed output and the program can resolve hostnames, open TCP
/// connections and make `wasi:http/client` requests.
fn build_state(args: &[&str]) -> State {
    let mut builder = WasiCtxBuilder::new();
    builder
        .inherit_stdio()
        .inherit_env()
        .inherit_network()
        .allow_ip_name_lookup(true)
        .allow_tcp(true);
    // The host filesystem as the process sees it — `canon run` is a
    // developer's tool: `/` for absolute paths, the working directory
    // as `.` for relative ones (codegen picks the preopen by name).
    builder
        .preopened_dir("/", "/", FsPerms::ReadWrite)
        .expect("the root directory opens")
        .preopened_dir(".", ".", FsPerms::ReadWrite)
        .expect("the working directory opens");
    if !args.is_empty() {
        builder.args(args);
    }
    State::new(builder.build())
}

/// Runs a WASI HTTP P3 `service` component as an HTTP server.
///
/// `bytes` must be a valid component produced by `codegen::generate` that
/// exports `wasi:http/handler.handle` (i.e. matches the `wasi:http/service`
/// world). The server binds to `addr` and forwards each accepted HTTP/1.1
/// request to the guest's `handle` function via
/// `wasmtime-wasi-http`'s P3 bridge.
///
/// `web` is the fullstack mode: when a web bundle is given, GET requests
/// for the paths it owns (`/`, `/index.html`, `/canon-web.js`,
/// `/<stem>.wasm`) are answered from memory and every other request
/// dispatches to the guest — frontend and backend on one origin. A
/// browser navigation (`Accept: text/html`) the guest answers `404`
/// gets `index.html`, so a client-side route survives a reload.
///
/// This blocks the calling thread until the listener is shut down
/// (currently never — there's no graceful-shutdown wiring yet; killing
/// the process is the supported way to stop). Errors during accept /
/// dispatch are logged to stderr but don't terminate the server; a
/// fatal bind error is fatal.
pub fn serve(
    server: Option<&[u8]>,
    addr: std::net::SocketAddr,
    web: Option<crate::webhost::WebAssets>,
) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| {
            eprintln!("error: could not start tokio runtime: {e}");
            std::process::exit(1);
        });

    runtime.block_on(async move {
        if let Err(err) = serve_async(server, addr, web).await {
            eprintln!("error: {err:?}");
            std::process::exit(1);
        }
    });
}

/// A server component, ready to be instantiated for a connection.
type Prepared = (
    Engine,
    std::sync::Arc<wasmtime_wasi_http::p3::bindings::ServicePre<State>>,
);

fn prepared(bytes: &[u8]) -> wasmtime::Result<Prepared> {
    let engine = build_engine()?;
    let component = Component::new(&engine, bytes)
        .map_err(|e| wasmtime::Error::msg(format!("invalid wasm component: {e:?}")))?;
    // Pre-instantiate so per-connection setup is just `instantiate_async`
    // against the already-typed component. Mirrors how `wasmtime serve`
    // and the wasmtime-wasi-http test fixtures structure things.
    let pre = build_linker(&engine)?.instantiate_pre(&component)?;
    let pre = wasmtime_wasi_http::p3::bindings::ServicePre::new(pre)?;
    Ok((engine, std::sync::Arc::new(pre)))
}

async fn serve_async(
    server: Option<&[u8]>,
    addr: std::net::SocketAddr,
    web: Option<crate::webhost::WebAssets>,
) -> wasmtime::Result<()> {
    let server = server.map(prepared).transpose()?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| wasmtime::Error::msg(format!("bind {addr}: {e}")))?;
    let bound = listener.local_addr().unwrap_or(addr);
    eprintln!("canon run --addr {addr}: listening on http://{bound}");
    let web = web.map(std::sync::Arc::new);

    // Accept loop. Each connection gets its own task with its own
    // wasmtime `Store` so guest state is connection-scoped — a panic /
    // trap in one request can't poison another connection. This matches
    // how `wasmtime serve` runs the proxy world today.
    loop {
        let (socket, peer) = match listener.accept().await {
            Ok(p) => p,
            Err(e) => {
                eprintln!("canon run --addr: accept error: {e}");
                continue;
            }
        };
        let (server, web) = (server.clone(), web.clone());
        tokio::spawn(async move {
            if let Err(e) = serve_connection(server, socket, web).await {
                eprintln!("canon run --addr: {peer}: {e:?}");
            }
        });
    }
}

/// Serves a single accepted TCP connection: instantiate the component
/// into a fresh `Store`, run hyper's HTTP/1.1 state machine against it,
/// and dispatch each request through `Service::handle`.
async fn serve_connection(
    server: Option<Prepared>,
    socket: tokio::net::TcpStream,
    web: Option<std::sync::Arc<crate::webhost::WebAssets>>,
) -> wasmtime::Result<()> {
    use hyper::service::service_fn;
    use std::sync::Arc;

    // One `Store` per connection. We *could* share across requests on
    // the same keep-alive connection, but a fresh store makes the
    // resource-table boundaries crisp and matches the lifetime
    // semantics wasi:http components expect (request resource owned by
    // a single invocation).
    // `Service` is not `Clone`, but its methods take `&self` and the
    // hyper service closure needs to be reusable across keep-alive
    // requests, so we own it through an `Arc`.
    let has_server = server.is_some();
    let guest = match server {
        Some((engine, pre)) => {
            let mut store = Store::new(&engine, build_state(&[]));
            store.limiter(|state| &mut state.heap);
            match pre.instantiate_async(&mut store).await {
                Ok(service) => Some((Arc::new(service), Arc::new(tokio::sync::Mutex::new(store)))),
                Err(e) => {
                    eprintln!("canon run --addr: no room for a request: {e:?}");
                    None
                }
            }
        }
        None => None,
    };

    let io = hyper_util::rt::TokioIo::new(socket);
    let conn_service = service_fn(move |req: http::Request<hyper::body::Incoming>| {
        use http_body_util::BodyExt;
        let req = req.map(|body| {
            body.map_err(|e| ErrorCode::InternalError(Some(format!("hyper body: {e}"))))
                .boxed_unsync()
        });
        let (guest, web) = (guest.clone(), web.clone());
        async move {
            match guest {
                Some((service, store)) => route(service, store, web, req).await,
                None if !has_server => Ok(match page(web.as_deref(), &req) {
                    Some((mime, body)) => asset_response(mime, &body),
                    None => failure(http::StatusCode::NOT_FOUND, "not found".into()),
                }),
                None => Ok(failure(
                    http::StatusCode::SERVICE_UNAVAILABLE,
                    "the server is out of room\n".into(),
                )),
            }
        }
    });

    if let Err(e) = hyper::server::conn::http1::Builder::new()
        .keep_alive(true)
        .serve_connection(io, conn_service)
        .await
    {
        return Err(wasmtime::Error::msg(format!("hyper: {e}")));
    }
    Ok(())
}

/// Bridges one hyper request to the guest's `wasi:http/handler.handle`.
///
/// Conversion in/out of `wasmtime-wasi-http`'s P3 `Request` / `Response`
/// is done with the library's own `from_http` / `into_http` helpers — we
/// don't touch resource tables directly. The guest returns either an
/// owned `Response` resource or an `error-code`; the latter is
/// translated to a `500 Internal Server Error` with the WIT error name
/// in the body so problems are debuggable without a separate log.
/// Fullstack mode: the web bundle owns its four paths; the guest never
/// sees them. Everything else is the backend's, except a page navigation
/// the backend has no answer for: it gets the shell, so the app routes
/// the address itself.
async fn route(
    service: std::sync::Arc<wasmtime_wasi_http::p3::bindings::Service>,
    store: std::sync::Arc<tokio::sync::Mutex<Store<State>>>,
    web: Option<std::sync::Arc<crate::webhost::WebAssets>>,
    req: http::Request<UnsyncBoxBody<Bytes, ErrorCode>>,
) -> wasmtime::Result<http::Response<UnsyncBoxBody<Bytes, ErrorCode>>> {
    let Some(assets) = web.filter(|_| req.method() == http::Method::GET) else {
        return dispatch_request(service, store, req).await;
    };
    if let Some((mime, body)) = assets.get(req.uri().path()) {
        return Ok(asset_response(mime, body));
    }
    let navigation = is_navigation(&req);
    let response = dispatch_request(service, store, req).await?;
    match (navigation, response.status()) {
        (true, http::StatusCode::NOT_FOUND) => {
            let (mime, body) = assets.get("/").expect("the bundle owns `/`");
            Ok(asset_response(mime, body))
        }
        _ => Ok(response),
    }
}

/// Whether `req` is a page navigation: what the app routes itself.
fn is_navigation<T>(req: &http::Request<T>) -> bool {
    let accept = req.headers().get(http::header::ACCEPT);
    accept
        .and_then(|accept| accept.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"))
}

/// What a web app with no server answers `req`: its bundle and the files beside
/// it, and its page to a navigation that nothing else answers.
fn page<'a, T>(
    web: Option<&'a crate::webhost::WebAssets>,
    req: &http::Request<T>,
) -> Option<(&'static str, std::borrow::Cow<'a, [u8]>)> {
    let web = web?;
    let found = web.serve(req.uri().path());
    found.or_else(|| web.serve("/").filter(|_| is_navigation(req)))
}

async fn dispatch_request(
    service: std::sync::Arc<wasmtime_wasi_http::p3::bindings::Service>,
    store: std::sync::Arc<tokio::sync::Mutex<Store<State>>>,
    req: http::Request<UnsyncBoxBody<Bytes, ErrorCode>>,
) -> wasmtime::Result<http::Response<UnsyncBoxBody<Bytes, ErrorCode>>> {
    use http_body_util::BodyExt;
    use wasmtime_wasi_http::p3::Request;

    let (wasi_req, io_fut) = Request::from_http(wasmtime_wasi_http::default_hooks(), req);

    // The whole request lifecycle — calling the guest, converting the
    // returned response resource, and consuming its body — must happen
    // inside one `run_concurrent` scope. The guest's body/trailers
    // reach us through host-side pipe tasks registered on the store,
    // and those tasks are only polled while `run_concurrent` drives
    // the store. So the scope runs on its own task: it hands the head
    // back as soon as the guest returns and keeps driving the store,
    // forwarding each body frame to hyper as the guest writes it.
    let (head_tx, head_rx) = tokio::sync::oneshot::channel();
    let (frame_tx, frame_rx) = tokio::sync::mpsc::channel(8);
    tokio::spawn(async move {
        let mut guard = store.lock().await;
        let outcome = guard
            .run_concurrent(async move |store| -> wasmtime::Result<()> {
                match service.handle(store, wasi_req).await? {
                    Ok(resp) => {
                        // `into_http` wires the guest's body stream into a
                        // hyper-compatible body. The `async { Ok(()) }`
                        // future is the host-side completion signal; we
                        // have no late-stage processing to report.
                        let resp = store.with(|mut s| resp.into_http(&mut s, async { Ok(()) }))?;
                        let (parts, mut body) = resp.into_parts();
                        let _ = head_tx.send(Ok(parts));
                        while let Some(frame) = body.frame().await {
                            let frame = frame.map_err(|e| {
                                ErrorCode::InternalError(Some(format!("guest body: {e:?}")))
                            });
                            if frame_tx.send(frame).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        let _ = head_tx.send(Err(err));
                    }
                }
                Ok(())
            })
            .await
            .and_then(|inner| inner);
        drop(guard);
        if let Err(e) = outcome {
            // Hyper reports a failed service closure as an opaque
            // "error from user's Service"; log the underlying wasmtime
            // error (trap, missing export, canonical-ABI violation)
            // here where it's still visible.
            eprintln!("canon run --addr: handler dispatch failed: {e:?}");
        }
        // Drive the request-body-processing future to completion so the
        // guest sees `Ok(())` (body fully consumed) rather than a dangling
        // future error.
        let _ = io_fut.await;
    });

    let response = match head_rx.await {
        Ok(Ok(parts)) => http::Response::from_parts(parts, Frames(frame_rx).boxed_unsync()),
        Ok(Err(err)) => failure(
            http::StatusCode::INTERNAL_SERVER_ERROR,
            format!("wasi:http/handler returned error: {err:?}\n"),
        ),
        Err(_) => failure(
            http::StatusCode::INTERNAL_SERVER_ERROR,
            "the server failed to answer\n".into(),
        ),
    };
    Ok(response)
}

/// A response body fed frame by frame from the task driving the guest.
struct Frames(tokio::sync::mpsc::Receiver<Result<hyper::body::Frame<Bytes>, ErrorCode>>);

impl hyper::body::Body for Frames {
    type Data = Bytes;
    type Error = ErrorCode;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, ErrorCode>>> {
        self.0.poll_recv(cx)
    }
}

/// A static-asset response for fullstack mode — the web bundle's answer
/// shaped like the guest's, so hyper serves both through one service.
fn asset_response(
    mime: &'static str,
    body: &[u8],
) -> http::Response<UnsyncBoxBody<Bytes, ErrorCode>> {
    use http_body_util::{BodyExt, Full};
    let body = Full::new(Bytes::copy_from_slice(body))
        .map_err(|never| match never {})
        .boxed_unsync();
    http::Response::builder()
        .status(http::StatusCode::OK)
        .header(http::header::CONTENT_TYPE, mime)
        .body(body)
        .expect("static response builder shape is valid")
}

/// What the server itself answers when the guest gave no response, so the
/// failure surfaces over the wire (and in `curl -v`) instead of dropping
/// the connection.
fn failure(
    status: http::StatusCode,
    said: String,
) -> http::Response<UnsyncBoxBody<Bytes, ErrorCode>> {
    use http_body_util::{BodyExt, Full};
    let body = Full::new(Bytes::from(said))
        .map_err(|never| match never {})
        .boxed_unsync();
    http::Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(body)
        .expect("static response builder shape is valid")
}

/// A web or fullstack package as a desktop app: the window's requests are
/// answered in this process, by the bundle and, for a fullstack package,
/// the server component, with no port anything else could reach.
pub struct App {
    runtime: tokio::runtime::Runtime,
    server: Option<Prepared>,
    web: std::sync::Arc<crate::webhost::WebAssets>,
}

impl App {
    pub fn new(web: crate::webhost::WebAssets, server: Option<&[u8]>) -> wasmtime::Result<App> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(App {
            runtime,
            server: server.map(prepared).transpose()?,
            web: std::sync::Arc::new(web),
        })
    }

    /// Answer `req`, handing the response to `done` once it is whole.
    pub fn respond(
        &self,
        req: http::Request<Vec<u8>>,
        done: impl FnOnce(http::Response<Vec<u8>>) + Send + 'static,
    ) {
        use http_body_util::{BodyExt, Full};
        let Some((engine, pre)) = self.server.clone() else {
            let mut response = http::Response::new(Vec::new());
            match page(Some(&self.web), &req) {
                Some((mime, body)) => {
                    *response.body_mut() = body.into_owned();
                    response.headers_mut().insert(
                        http::header::CONTENT_TYPE,
                        http::HeaderValue::from_static(mime),
                    );
                }
                None => *response.status_mut() = http::StatusCode::NOT_FOUND,
            }
            done(response);
            return;
        };
        let web = self.web.clone();
        self.runtime.spawn(async move {
            let req = req.map(|body| {
                Full::new(Bytes::from(body))
                    .map_err(|never| match never {})
                    .boxed_unsync()
            });
            let answered = async {
                let mut store = Store::new(&engine, build_state(&[]));
                store.limiter(|state| &mut state.heap);
                let service = std::sync::Arc::new(pre.instantiate_async(&mut store).await?);
                let store = std::sync::Arc::new(tokio::sync::Mutex::new(store));
                let response = route(service, store, Some(web), req).await?;
                let (parts, body) = response.into_parts();
                let body = body
                    .collect()
                    .await
                    .map_err(|e| wasmtime::Error::msg(format!("{e:?}")))?;
                Ok::<_, wasmtime::Error>(http::Response::from_parts(
                    parts,
                    body.to_bytes().to_vec(),
                ))
            };
            done(answered.await.unwrap_or_else(|e| {
                eprintln!("error: {e:?}");
                let mut response = http::Response::new(Vec::new());
                *response.status_mut() = http::StatusCode::INTERNAL_SERVER_ERROR;
                response
            }));
        });
    }
}
