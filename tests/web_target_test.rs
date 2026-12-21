//! Web target (docs/src/reference/web-target.md): a program defining the Elm-triple
//! (`init` / `update` / `view`) compiles to a self-contained core
//! module plus the JS-host bundle. In the browser, `canon-web.js`
//! drives the ABI; this test drives the *same* ABI from wasmtime
//! (plain core module, no component wrapper) so the whole loop —
//! model init, message dispatch in `update`, HTML rendering in
//! `view` — is pinned without needing a browser in CI:
//!
//!   init()                       -> i64        opaque model
//!   update(model, msg_ptr, len)  -> i64
//!   view(model)                  -> (i32, i32) UTF-8 HTML
//!   alloc(size)                  -> i32
//!
//! The five stdout imports are stubbed no-ops, exactly like the JS
//! host's console stubs.

mod common;

use std::path::PathBuf;
use std::process::Command;
use wasmtime::{Engine, Instance, Linker, Module, Store, TypedFunc};

const COUNTER_SRC: &str = r#"Button * Div * H1 * Span <- ui

Init = Model

Model = Int

Model => Html {
    H1("Canon Counter")
        -> Joined(Msg("Decrement") -> Button("-"))
        -> Joined(Model -> String -> Span)
        -> Joined(Msg("Increment") -> Button("+"))
        -> Div
}

Unit => Init {
    Model(0)
}

Model * Msg => Model {
    Msg -> (
        * "Decrement" { Model -> Difference(1) -> Model }
        * "Increment" { Model -> Sum(1) -> Model }
        * String { Model }
    )
}
"#;

struct WebApp {
    store: Store<()>,
    instance: Instance,
    init: TypedFunc<(), i64>,
    update: TypedFunc<(i64, i32, i32), i64>,
    view: TypedFunc<i64, (i32, i32)>,
    alloc: TypedFunc<i32, i32>,
}

impl WebApp {
    fn load(wasm: &[u8]) -> WebApp {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm).expect("web core module must load");
        let mut linker: Linker<()> = Linker::new(&engine);
        const STDOUT: &str = "wasi:cli/stdout@0.3.3";
        linker
            .func_wrap(STDOUT, "write-via-stream", |_: i32| -> i32 { 1 })
            .unwrap();
        linker
            .func_wrap(STDOUT, "[stream-new-0]write-via-stream", || -> i64 {
                (2i64 << 32) | 1
            })
            .unwrap();
        linker
            .func_wrap(
                STDOUT,
                "[stream-write-0]write-via-stream",
                |_: i32, _: i32, _: i32| -> i32 { 0 },
            )
            .unwrap();
        linker
            .func_wrap(
                STDOUT,
                "[stream-drop-writable-0]write-via-stream",
                |_: i32| {},
            )
            .unwrap();
        linker
            .func_wrap(
                STDOUT,
                "[future-drop-readable-1]write-via-stream",
                |_: i32| {},
            )
            .unwrap();
        let mut store = Store::new(&engine, ());
        let instance = linker
            .instantiate(&mut store, &module)
            .expect("instantiation must succeed with only stdout stubs");
        let init = instance.get_typed_func(&mut store, "init").unwrap();
        let update = instance
            .get_typed_func(&mut store, "update")
            .or_else(|_| instance.get_typed_func(&mut store, "update-json"))
            .unwrap();
        let view = instance.get_typed_func(&mut store, "view").unwrap();
        let alloc = instance.get_typed_func(&mut store, "alloc").unwrap();
        WebApp {
            store,
            instance,
            init,
            update,
            view,
            alloc,
        }
    }

    fn init(&mut self) -> i64 {
        self.init.call(&mut self.store, ()).expect("init")
    }

    fn send(&mut self, model: i64, msg: &str) -> i64 {
        let ptr = self
            .alloc
            .call(&mut self.store, msg.len() as i32)
            .expect("alloc");
        let memory = self
            .instance
            .get_memory(&mut self.store, "memory")
            .expect("memory export");
        memory
            .write(&mut self.store, ptr as usize, msg.as_bytes())
            .expect("msg write");
        self.update
            .call(&mut self.store, (model, ptr, msg.len() as i32))
            .expect("update")
    }

    fn render(&mut self, model: i64) -> String {
        let (ptr, len) = self.view.call(&mut self.store, model).expect("view");
        let memory = self
            .instance
            .get_memory(&mut self.store, "memory")
            .expect("memory export");
        let mut buf = vec![0u8; len as usize];
        memory
            .read(&self.store, ptr as usize, &mut buf)
            .expect("html read");
        String::from_utf8(buf).expect("view must return UTF-8")
    }
}

/// `canon build` on a web program writes the three-file bundle; the
/// wasm drives the full Elm loop under wasmtime.
#[test]
fn web_counter_full_loop() {
    let workdir = std::env::temp_dir().join(format!("canon_web_target_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("counter.can");
    std::fs::write(&src_path, COUNTER_SRC).unwrap();
    // The element vocabulary is the `ui` package; a loose file resolves
    // it through the dependencies beside it.
    common::vendor_from("examples/todo-fullstack", &workdir);

    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let out = Command::new(&canon_bin)
        .arg("build")
        .arg(&src_path)
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Bundle: <dir>/build/<stem>/{<stem>.wasm, canon-web.js, index.html}.
    let bundle = workdir.join("build").join("counter");
    for name in ["counter.wasm", "canon-web.js", "index.html"] {
        assert!(
            bundle.join(name).exists(),
            "expected bundle file `{name}` in {}",
            bundle.display()
        );
    }
    let index = std::fs::read_to_string(bundle.join("index.html")).unwrap();
    assert!(
        index.contains("canonWebStart(\"counter.wasm\""),
        "index.html must boot the app: {index}"
    );

    let wasm = std::fs::read(bundle.join("counter.wasm")).unwrap();
    let mut app = WebApp::load(&wasm);

    let model = app.init();
    let html = app.render(model);
    assert!(
        html.contains("<h1>Canon Counter</h1>"),
        "initial view must render the title, got: {html}"
    );
    assert!(
        html.contains("<span>0</span>"),
        "initial count must render 0, got: {html}"
    );
    assert!(
        html.contains("<button data-msg=\"Increment\">+</button>"),
        "buttons must carry data-msg attributes, got: {html}"
    );

    let model = app.send(model, "Increment");
    let model = app.send(model, "Increment");
    assert!(
        app.render(model).contains("<span>2</span>"),
        "two increments must render 2"
    );

    let model = app.send(model, "Decrement");
    let model = app.send(model, "Decrement");
    let model = app.send(model, "Decrement");
    assert!(
        app.render(model).contains("<span>-1</span>"),
        "negative counts must render with the sign (Int.String())"
    );

    // Unknown messages hit the catch-all arm and leave the model alone.
    let model = app.send(model, "Nonsense");
    assert!(
        app.render(model).contains("<span>-1</span>"),
        "unknown messages must be a no-op"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// The shipped `examples/todo-fullstack` frontend: build the real
/// package, drive the full add/toggle/delete/clear loop, and prove the
/// localStorage story — replaying the message log on a fresh instance
/// reproduces the exact same view (that is *how* the host persists,
/// since the model is a fold over messages).
#[test]
fn web_fullstack_example_loop_and_replay() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("todo-fullstack");

    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let out = Command::new(&canon_bin)
        .arg("build")
        .arg(&example)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build examples/todo-fullstack failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // A fullstack package builds its web bundle (named after the
    // package) and its server component side by side in `build/`.
    let build = example.join("build");
    let wasm_path = build.join("todo-fullstack.wasm");
    assert!(
        wasm_path.exists(),
        "expected {} after canon build",
        wasm_path.display()
    );

    // The generated shell must enable localStorage persistence, keyed
    // by the app's stem.
    let index = std::fs::read_to_string(build.join("index.html")).unwrap();
    assert!(
        index.contains("canonWebStart(\"todo-fullstack.wasm\"")
            && index.contains("\"canon:todo-fullstack\""),
        "index.html must boot the app with a persistence key: {index}"
    );

    let wasm = std::fs::read(&wasm_path).unwrap();

    // Messages the browser host would send, driving the whole feature
    // set. The same sequence is replayed below.
    let log = [
        r#"{"add":"buy milk"}"#,
        r#"{"toggle":3}"#,
        r#"{"delete":1}"#,
        r#""clear""#,
    ];

    let mut app = WebApp::load(&wasm);
    let mut model = app.init();
    let html = app.render(model);
    assert!(
        html.contains("<h1>Canon Todos</h1>"),
        "initial view must render the title: {html}"
    );
    assert_eq!(count(&html, "<li>"), 2, "two seed items: {html}");
    assert!(
        html.contains("data-msg-form=\"add\""),
        "add form must be present: {html}"
    );

    model = app.send(model, log[0]);
    let html = app.render(model);
    assert_eq!(count(&html, "<li>"), 3, "add appends an item: {html}");
    assert!(html.contains("buy milk"), "new item text present: {html}");

    model = app.send(model, log[1]);
    assert!(
        app.render(model).contains("<s>buy milk</s>"),
        "toggling the third item strikes it through"
    );

    model = app.send(model, log[2]);
    assert_eq!(
        count(&app.render(model), "<li>"),
        2,
        "delete removes an item"
    );

    model = app.send(model, log[3]);
    let live = app.render(model);
    assert!(
        !live.contains("<s>buy milk</s>"),
        "clear drops the completed item: {live}"
    );
    assert_eq!(
        count(&live, "<li>"),
        1,
        "one incomplete item remains: {live}"
    );

    // Persistence: a fresh instance that replays the saved message log
    // must land on the identical view — no model serialization needed.
    let mut replay = WebApp::load(&wasm);
    let mut rmodel = replay.init();
    for msg in log {
        rmodel = replay.send(rmodel, msg);
    }
    assert_eq!(
        replay.render(rmodel),
        live,
        "replaying the message log must reproduce the persisted view"
    );
}

const NAV_SRC: &str = r#"Init = Model

Model = String

Model => Html {
    <a href="/p/1" data-nav="Url:">{Model}</a>
}

Unit => Init {
    Model("boot")
}

Model * Msg => Model {
    Msg -> Model
}
"#;

/// The host itself, under node with a stub DOM: a `data-nav` click
/// pushes the address and sends `Url:` + the path, and boot and Back
/// send the current one. Needs `node`; a machine without it skips.
const NAV_DRIVER: &str = r#"
const fs = require("fs");
const [js, wasm] = process.argv.slice(2);
let url = new URL("http://app/start");
const on = {};
globalThis.location = { get pathname() { return url.pathname; }, get search() { return url.search; }, get hash() { return url.hash; } };
globalThis.history = { pushState(_, __, href) { url = new URL(href, url); } };
globalThis.window = { addEventListener(t, f) { on[t] = f; }, scrollTo() {} };
globalThis.document = { addEventListener() {} };
globalThis.fetch = async () => new Response(fs.readFileSync(wasm), { headers: { "content-type": "application/wasm" } });
const link = { dataset: { nav: "Url:" }, href: "http://app/p/1" };
const root = {
  innerHTML: "",
  addEventListener(t, f) { on["root:" + t] = f; },
  contains() { return true; },
  querySelector(sel) { return sel === "[data-nav]" && this.innerHTML.includes("data-nav") ? link : null; },
  querySelectorAll() { return []; },
};
const seen = () => root.innerHTML.replace(/<[^>]*>/g, "");
eval(fs.readFileSync(js, "utf8"));
(async () => {
  await window.canonWebStart("app.wasm", root);
  const boot = seen();
  on["root:click"]({ target: { closest: (s) => (s === "a[data-nav]" ? link : null) }, preventDefault() {} });
  const click = seen() + " " + url.pathname;
  url = new URL("http://app/start");
  on.popstate({});
  console.log([boot, click, seen()].join("|"));
})();
"#;

#[test]
fn web_data_nav_follows_the_address() {
    let node_ok = Command::new("node").arg("--version").output();
    if node_ok.map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipping: node not found");
        return;
    }
    let workdir = std::env::temp_dir().join(format!("canon_web_nav_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("nav.can");
    std::fs::write(&src_path, NAV_SRC).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&src_path)
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bundle = workdir.join("build").join("nav");
    let driver = workdir.join("driver.js");
    std::fs::write(&driver, NAV_DRIVER).unwrap();
    let run = Command::new("node")
        .arg(&driver)
        .arg(bundle.join("canon-web.js"))
        .arg(bundle.join("nav.wasm"))
        .output()
        .expect("node must spawn");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "Url:/start|Url:/p/1 /p/1|Url:/start",
        "stderr:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

const EVERY_SRC: &str = r#"Init = Model

Model = String

Model => Html {
    <div data-load="/n" data-every="5000" data-fetch-msg="N:">{Model}<input id="a"></div>
}

Unit => Init {
    Model("boot")
}

Model * Msg => Model {
    Msg -> Model
}
"#;

/// The host under node with a stub DOM: a `data-every` URL is fetched
/// again at each tick, and the swap the answer triggers keeps the text
/// and caret of the focused field. Needs `node`; a machine without it
/// skips.
const EVERY_DRIVER: &str = r#"
const fs = require("fs");
const [js, wasm] = process.argv.slice(2);
let fetched = 0;
const ticks = [];
globalThis.setInterval = (f, ms) => ticks.push([f, ms]);
globalThis.location = { pathname: "/", search: "", hash: "" };
globalThis.window = { addEventListener() {}, scrollTo() {} };
const typed = { id: "a", value: "half", selectionStart: 2, selectionEnd: 4 };
const fresh = { id: "a", value: "", focus() { this.focused = true; }, setSelectionRange(a, b) { this.caret = a + "-" + b; } };
globalThis.document = { addEventListener() {}, activeElement: typed, getElementById: (id) => (id === "a" ? fresh : null) };
globalThis.fetch = async (url) => url === "/n" ? new Response("" + ++fetched) : new Response(fs.readFileSync(wasm), { headers: { "content-type": "application/wasm" } });
const root = {
  innerHTML: "",
  addEventListener() {},
  contains() { return true; },
  querySelector() { return null; },
  querySelectorAll() { return [{ dataset: { load: "/n", every: "5000", fetchMsg: "N:" } }]; },
};
const seen = () => root.innerHTML.replace(/<[^>]*>/g, "");
const settle = () => new Promise((r) => setTimeout(r, 50));
eval(fs.readFileSync(js, "utf8"));
(async () => {
  await window.canonWebStart("app.wasm", root);
  await settle();
  const first = seen();
  ticks[0][0]();
  await settle();
  console.log([first, seen(), ticks.length + "x" + ticks[0][1], fresh.value, fresh.caret, fresh.focused].join("|"));
})();
"#;

#[test]
fn web_data_every_refreshes_and_keeps_the_focused_field() {
    let node_ok = Command::new("node").arg("--version").output();
    if node_ok.map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipping: node not found");
        return;
    }
    let workdir = std::env::temp_dir().join(format!("canon_web_every_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("every.can");
    std::fs::write(&src_path, EVERY_SRC).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&src_path)
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bundle = workdir.join("build").join("every");
    let driver = workdir.join("driver.js");
    std::fs::write(&driver, EVERY_DRIVER).unwrap();
    let run = Command::new("node")
        .arg(&driver)
        .arg(bundle.join("canon-web.js"))
        .arg(bundle.join("every.wasm"))
        .output()
        .expect("node must spawn");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "N:1|N:2|1x5000|half|2-4|true",
        "stderr:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

const SAVED_SRC: &str = r#"Init = Model

Model = String

Model => Html {
    <main>
        <div data-saved="theme" data-fetch-msg="T:"></div>
        <div data-save="theme" data-value="{Model}">{Model}</div>
    </main>
}

Unit => Init {
    Model("boot")
}

Model * Msg => Model {
    Msg -> Model
}
"#;

/// The host under node with a stub DOM: a `data-saved` key sends what
/// `localStorage` holds under it, once, and a `data-save` writes its
/// value each time the value changes. Needs `node`; a machine without
/// it skips.
const SAVED_DRIVER: &str = r#"
const fs = require("fs");
const [js, wasm] = process.argv.slice(2);
const writes = [];
globalThis.localStorage = { getItem: (k) => (k === "theme" ? "dark" : null), setItem: (k, v) => writes.push(k + "=" + v) };
globalThis.location = { pathname: "/", search: "", hash: "" };
globalThis.window = { addEventListener() {}, scrollTo() {} };
globalThis.document = { addEventListener() {}, activeElement: null };
globalThis.fetch = async () => new Response(fs.readFileSync(wasm), { headers: { "content-type": "application/wasm" } });
const root = {
  innerHTML: "",
  addEventListener() {},
  contains() { return true; },
  querySelector() { return null; },
  querySelectorAll(sel) {
    const attr = sel.slice(1, -1);
    return [...root.innerHTML.matchAll(/<div ([^>]*)>/g)]
      .map(([, attrs]) => Object.fromEntries([...attrs.matchAll(/data-([\w-]+)="([^"]*)"/g)]
        .map(([, k, v]) => [k.replace(/-(\w)/g, (_, c) => c.toUpperCase()), v])))
      .filter((dataset) => attr.slice(5) in dataset)
      .map((dataset) => ({ dataset }));
  },
};
const settle = () => new Promise((r) => setTimeout(r, 50));
eval(fs.readFileSync(js, "utf8"));
(async () => {
  await window.canonWebStart("app.wasm", root);
  await settle();
  console.log([root.innerHTML.replace(/<[^>]*>/g, "").trim(), writes.join(",")].join("|"));
})();
"#;

#[test]
fn web_data_saved_reads_and_data_save_writes_local_storage() {
    let node_ok = Command::new("node").arg("--version").output();
    if node_ok.map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipping: node not found");
        return;
    }
    let workdir = std::env::temp_dir().join(format!("canon_web_saved_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("saved.can");
    std::fs::write(&src_path, SAVED_SRC).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&src_path)
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bundle = workdir.join("build").join("saved");
    let driver = workdir.join("driver.js");
    std::fs::write(&driver, SAVED_DRIVER).unwrap();
    let run = Command::new("node")
        .arg(&driver)
        .arg(bundle.join("canon-web.js"))
        .arg(bundle.join("saved.wasm"))
        .output()
        .expect("node must spawn");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "T:dark|theme=boot,theme=T:dark",
        "stderr:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
