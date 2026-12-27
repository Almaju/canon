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

const COUNTER_SRC: &str = r#"Button & Div & H1 & Span from ui

Init = Model
Model = Int

Model & Msg -> Model
  Model = Model + 1 when Msg = "Increment"
  Model = Model - 1 when Msg = "Decrement"
  Model = Model when Msg = (Text without ("Decrement" | "Increment"))

Model -> Html
  Html = Div(
    Html = "{H1(Html = "Canon Counter")}{Button(Msg = "Decrement" & Html = "-")}{Span(Html = Text(Model))}{
      Button(Msg = "Increment" & Html = "+")
    }"
  )

Nothing -> Init
  Init = Model(0)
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

/// A package whose update takes one message type of a dependency's
/// (`Frame & Model -> Model`, `Frame from game`) is a web app: the entry
/// scan sees its own files only, and the frame arrives as
/// `{"frame":{…}}`.
#[test]
fn web_update_takes_a_dependency_message_type() {
    let dir = std::env::temp_dir().join(format!("canon_web_dep_message_{}", std::process::id()));
    let game = dir.join("src").join("game@0.1.0");
    std::fs::create_dir_all(&game).unwrap();
    std::fs::write(game.join("elapsed.can"), "Elapsed = Int\n").unwrap();
    std::fs::write(game.join("frame.can"), "Frame = Elapsed & Held\n").unwrap();
    std::fs::write(game.join("held.can"), "Held = List(Text)\n").unwrap();
    std::fs::write(
        dir.join("src").join("main.can"),
        r"Frame from game

Frame & Model -> Model
  Model = Elapsed(Frame) + Model

Init = Model
Model = Int

Model -> Html
  Html = <p>{Model}</p>

Nothing -> Init
  Init = 0
",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&dir)
        .output()
        .expect("canon build must spawn");
    assert!(
        out.status.success(),
        "canon build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stem = dir.file_name().unwrap().to_str().unwrap();
    let wasm = std::fs::read(dir.join("build").join(format!("{stem}.wasm"))).unwrap();
    let mut app = WebApp::load(&wasm);
    let mut model = app.init();
    for _ in 0..2 {
        model = app.send(model, r#"{"frame":{"elapsed":16,"held":["Space"]}}"#);
    }
    model = app.send(model, r#"{"other":1}"#);
    assert_eq!(app.render(model), "<p>32</p>");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app whose update takes a typed message is read its JSON through
/// `Model * Json => Model`; a list still writes itself with `Json`, under
/// the reference generator as under `canonc`.
#[test]
fn web_typed_message_app_writes_a_list_as_json() {
    let dir = std::env::temp_dir().join(format!("canon_web_list_json_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src").join("main.can"),
        r#"Badge = Int & Text
Badges = List(Badge)
Go = Int & Text

Go & Model -> Model
  Model = Int(Go)

Init = Model
Model = Int

Model -> Html
  Html = <p>{Length(Encoded(Badges = List(Badge(1 & "a"))))}</p>

Nothing -> Init
  Init = 0
"#,
    )
    .unwrap();
    for reference in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_canon"));
        command.arg("build").arg(&dir);
        if reference {
            command.env("CANON_REFERENCE", "1");
        }
        let out = command.output().expect("canon build must spawn");
        assert!(
            out.status.success(),
            "canon build failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stem = dir.file_name().unwrap().to_str().unwrap();
        let wasm = std::fs::read(dir.join("build").join(format!("{stem}.wasm"))).unwrap();
        let mut app = WebApp::load(&wasm);
        let model = app.init();
        assert_eq!(app.render(model), "<p>24</p>");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A browser's stack is small: a long text in a message is read in
/// constant stack, by both generators.
#[test]
fn web_reads_a_long_text_in_constant_stack() {
    let dir = std::env::temp_dir().join(format!("canon_web_long_text_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src").join("main.can"),
        r#"Count = Int
Go = Count & Said

Go & Model -> Model
  Model = Length(Said(Go)) + Count(Go)

Init = Model
Model = Int

Model -> Html
  Html = <p>{Model}</p>

Nothing -> Init
  Init = 0

Said = Text
"#,
    )
    .unwrap();
    for reference in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_canon"));
        command.arg("build").arg(&dir);
        if reference {
            command.env("CANON_REFERENCE", "1");
        }
        let out = command.output().expect("canon build must spawn");
        assert!(
            out.status.success(),
            "canon build failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stem = dir.file_name().unwrap().to_str().unwrap();
        let wasm = std::fs::read(dir.join("build").join(format!("{stem}.wasm"))).unwrap();
        let mut app = WebApp::load(&wasm);
        let model = app.init();
        let text = "a".repeat(20_000);
        let model = app.send(model, &format!(r#"{{"go":{{"count":1,"said":"{text}"}}}}"#));
        assert_eq!(app.render(model), "<p>20001</p>");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A message and a model that are both plain texts: the update takes the
/// model first, and the page draws what it gives.
#[test]
fn web_update_takes_a_message_and_a_model_of_one_kind() {
    let dir = std::env::temp_dir().join(format!("canon_web_page_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src").join("main.can"),
        r#"Init = Page
Msg = Text

Msg & Page -> Page
  Page = Msg

Nothing -> Init
  Init = "intro"

Page = Text

Page -> Html
  Html = <p>{Page}</p>
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&dir)
        .output()
        .expect("canon build must spawn");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "canon build failed:\n{stderr}");
    let stem = dir.file_name().unwrap().to_str().unwrap();
    let wasm = std::fs::read(dir.join("build").join(format!("{stem}.wasm"))).unwrap();
    let mut app = WebApp::load(&wasm);
    let model = app.init();
    assert_eq!(app.render(model), "<p>intro</p>");
    let model = app.send(model, "guide");
    assert_eq!(app.render(model), "<p>guide</p>");
    let _ = std::fs::remove_dir_all(&dir);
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

/// Build `src` as a web app, serve its bundle beside `page` (the
/// driver, at every path the bundle does not hold) and load it in
/// headless Chrome: the driver writes its answer into `<pre id="out">`.
/// `None` on a machine without Chrome, which skips.
fn in_browser(name: &str, src: &str, page: &str, path: &str) -> Option<String> {
    let chrome = ["google-chrome", "chromium", "chromium-browser"]
        .into_iter()
        .find(|c| {
            Command::new(c)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })?;
    let workdir = std::env::temp_dir().join(format!("canon_web_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join(format!("{name}.can"));
    std::fs::write(&src_path, src).unwrap();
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
    let bundle = workdir.join("build").join(name);
    std::fs::rename(bundle.join(format!("{name}.wasm")), bundle.join("app.wasm")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let page = page.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]);
            let file = head
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches('/');
            let (kind, body) = match std::fs::read(bundle.join(file)) {
                Ok(bytes) if !file.is_empty() => (
                    if file.ends_with(".wasm") {
                        "application/wasm"
                    } else {
                        "text/javascript"
                    },
                    bytes,
                ),
                _ => ("text/html", page.clone().into_bytes()),
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = std::io::Write::write_all(&mut stream, reply.as_bytes());
            let _ = std::io::Write::write_all(&mut stream, &body);
        }
    });
    let run = Command::new(chrome)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--virtual-time-budget=10000",
            "--dump-dom",
        ])
        .arg(format!(
            "--user-data-dir={}",
            workdir.join("profile").display()
        ))
        .arg(format!("http://127.0.0.1:{port}{path}"))
        .output()
        .expect("chrome must spawn");
    let dom = String::from_utf8_lossy(&run.stdout);
    let answer = dom
        .split("<pre id=\"out\">")
        .nth(1)
        .and_then(|s| s.split("</pre>").next());
    Some(
        answer
            .unwrap_or_else(|| panic!("no answer in the page:\n{dom}"))
            .to_string(),
    )
}

const NAV_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <a href="/p/1" data-nav="Url:">{Model}</a>

Nothing -> Init
  Init = Model("boot")
"#;

/// A `data-nav` click pushes the address and sends `Url:` + the path,
/// and boot and Back send the current one.
const NAV_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  await canonWebStart("/app.wasm", app);
  const boot = app.textContent;
  app.querySelector("a").click();
  const click = app.textContent + " " + location.pathname;
  history.pushState(null, "", "/start");
  dispatchEvent(new PopStateEvent("popstate"));
  document.getElementById("out").textContent = [boot, click, app.textContent].join("|");
})();
</script>"#;

#[test]
fn web_data_nav_follows_the_address() {
    let Some(answer) = in_browser("nav", NAV_SRC, NAV_PAGE, "/start") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "Url:/start|Url:/p/1 /p/1|Url:/start");
}

const SCROLL_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <div><nav id="side"><button data-msg="Nav:b">b</button><p>side</p></nav><main id="page"><p>{Model}</p></main></div>

Nothing -> Init
  Init = Model("a")
"#;

/// A page change takes every scrolled box back to the top, except the
/// one holding what was clicked: the sidebar keeps its place.
const SCROLL_PAGE: &str = r#"<style>#side,#page{height:50px;overflow:auto}#side p,#page p{height:500px}</style>
<div id="app"></div><pre id="out"></pre>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  const settle = () => new Promise((r) => setTimeout(r, 50));
  await canonWebStart("/app.wasm", app);
  const side = document.getElementById("side");
  const page = document.getElementById("page");
  side.scrollTop = 40;
  page.scrollTop = 200;
  side.querySelector("button").click();
  await settle();
  document.getElementById("out").textContent = [page.textContent, side.scrollTop, page.scrollTop].join("|");
})();
</script>"#;

#[test]
fn web_page_change_scrolls_back_to_the_top() {
    let Some(answer) = in_browser("scroll", SCROLL_SRC, SCROLL_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "Nav:b|40|0");
}

const ESCAPE_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <div><p data-msg-escape="Outer">{Model}</p><p data-msg-escape="Inner">open</p></div>

Nothing -> Init
  Init = Model("a")
"#;

/// Escape sends the last `data-msg-escape` of the render: the overlay
/// opened last closes first.
const ESCAPE_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  const settle = () => new Promise((r) => setTimeout(r, 50));
  await canonWebStart("/app.wasm", app);
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await settle();
  const before = app.querySelector("p").textContent;
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await settle();
  document.getElementById("out").textContent = [before, app.querySelector("p").textContent].join("|");
})();
</script>"#;

#[test]
fn web_escape_sends_the_last_data_msg_escape() {
    let Some(answer) = in_browser("escape", ESCAPE_SRC, ESCAPE_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "a|Inner");
}

const EVERY_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <div data-load="/n" data-every="5000" data-fetch-msg="N:">{Model}<input id="a"></div>

Nothing -> Init
  Init = Model("boot")
"#;

/// A `data-every` URL is fetched again at each tick, and the render
/// the answer triggers leaves the field being typed in untouched: the
/// same element, its text, caret and focus.
const EVERY_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script>
let fetched = 0;
const ticks = [];
const real = fetch;
window.fetch = (url, init) => url === "/n" ? Promise.resolve(new Response("" + ++fetched)) : real(url, init);
window.setInterval = (f, ms) => ticks.push([f, ms]);
</script>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  const settle = () => new Promise((r) => setTimeout(r, 50));
  await canonWebStart("/app.wasm", app);
  await settle();
  const first = app.textContent;
  const field = document.getElementById("a");
  field.focus();
  field.value = "half";
  field.setSelectionRange(2, 4);
  ticks[0][0]();
  await settle();
  const now = document.getElementById("a");
  document.getElementById("out").textContent = [first, app.textContent, ticks.length + "x" + ticks[0][1], now.value,
    now.selectionStart + "-" + now.selectionEnd, document.activeElement === now, now === field].join("|");
})();
</script>"#;

#[test]
fn web_data_every_refreshes_and_keeps_the_focused_field() {
    let Some(answer) = in_browser("every", EVERY_SRC, EVERY_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "N:1|N:2|1x5000|half|2-4|true|true");
}

const SAVED_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <main>
        <div data-saved="theme" data-fetch-msg="T:"></div>
        <div data-save="theme" data-value="{Model}">{Model}</div>
    </main>

Nothing -> Init
  Init = Model("boot")
"#;

/// A `data-saved` key sends what `localStorage` holds under it, once,
/// and a `data-save` writes its value each time the value changes.
const SAVED_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script>
localStorage.setItem("theme", "dark");
const writes = [];
const set = Storage.prototype.setItem;
Storage.prototype.setItem = function (k, v) { writes.push(k + "=" + v); return set.call(this, k, v); };
</script>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  await canonWebStart("/app.wasm", app);
  await new Promise((r) => setTimeout(r, 50));
  document.getElementById("out").textContent = [app.textContent.trim(), writes.join(",")].join("|");
})();
</script>"#;

#[test]
fn web_data_saved_reads_and_data_save_writes_local_storage() {
    let Some(answer) = in_browser("saved", SAVED_SRC, SAVED_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "T:dark|theme=boot,theme=T:dark");
}

const DRAG_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <div id="sheet" style="position:relative;width:200px;height:100px;transform:scale(2);transform-origin:0 0">
        <b id="knob" style="position:absolute;left:10px;top:20px" data-msg-drag="M:" data-msg="Click">{Model}</b>
    </div>

Nothing -> Init
  Init = Model("boot")
"#;

/// A `data-msg-drag` element sends where it now sits in its offset
/// parent, in the parent's pixels when the parent is scaled; the log
/// keeps only the drag's last message, and the click that ends the
/// drag is not sent.
const DRAG_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  localStorage.clear();
  await canonWebStart("/app.wasm", app, "drag");
  const knob = () => document.getElementById("knob");
  const box = knob().getBoundingClientRect();
  const at = (type, x, y, el) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, clientX: box.left + 4 + x, clientY: box.top + 4 + y }));
  at("pointerdown", 0, 0, knob());
  at("pointermove", 1, 1, window);
  const still = app.textContent.trim();
  at("pointermove", 20, 10, window);
  at("pointermove", 40, 60, window);
  at("pointerup", 40, 60, window);
  knob().click();
  document.getElementById("out").textContent = [still, app.textContent.trim(), localStorage.getItem("drag")].join("|");
})();
</script>"#;

#[test]
fn web_data_msg_drag_sends_the_place_in_the_parent() {
    let Some(answer) = in_browser("drag", DRAG_SRC, DRAG_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, r#"boot|M:30,50|["M:30,50"]"#);
}

const FRAME_SRC: &str = r#"Elapsed = Int
Frame = Elapsed & Held

Frame & Model -> Model
  Model = Folded(Held(Frame) & Keys = "{Elapsed(Frame)}" & (Keys & Text -> Keys = "{Keys} {Text}"))

Held = List(Text)
Init = Model
Keys = Text
Model = Text

Model -> Html
  Html = <div data-msg-frame="frame">{Model}</div>

Nothing -> Init
  Init = Model("boot")
"#;

/// While a `data-msg-frame` element is in the render, every animation
/// frame (driven here by hand) sends the milliseconds since the
/// previous one and the keys held, read as the app's one message type,
/// `Frame`, with no union around it; the first
/// frame only starts the clock, and frames stay out of the persisted log.
const FRAME_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script>
const queued = [];
window.requestAnimationFrame = (f) => queued.push(f);
const frame = (now) => queued.splice(0).forEach((f) => f(now));
</script>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  localStorage.clear();
  await canonWebStart("/app.wasm", app, "frame");
  frame(1000);
  const boot = app.textContent.trim();
  window.dispatchEvent(new KeyboardEvent("keydown", { code: "ArrowLeft" }));
  window.dispatchEvent(new KeyboardEvent("keydown", { code: "Space" }));
  frame(1016);
  const held = app.textContent.trim();
  window.dispatchEvent(new KeyboardEvent("keyup", { code: "ArrowLeft" }));
  frame(1050);
  document.getElementById("out").textContent = [boot, held, app.textContent.trim(), localStorage.getItem("frame")].join("|");
})();
</script>"#;

#[test]
fn web_data_msg_frame_sends_the_keys_held_each_frame() {
    let Some(answer) = in_browser("frame", FRAME_SRC, FRAME_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "boot|16 ArrowLeft Space|34 Space|");
}

const DROP_SRC: &str = r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <div style="position:relative;width:300px;height:100px">
        <b id="knob" style="position:absolute;left:0;top:0;width:20px;height:20px" data-msg-drag="M:">{Model}</b>
        <i id="bin" style="position:absolute;left:200px;top:0;width:50px;height:50px" data-msg-drop="Dropped"><u id="lid">x</u></i>
    </div>

Nothing -> Init
  Init = Model("boot")
"#;

/// A drag released over a `data-msg-drop` element, or inside one,
/// sends its message; one released elsewhere sends nothing more.
const DROP_PAGE: &str = r#"<div id="app"></div><pre id="out"></pre>
<script src="/canon-web.js"></script>
<script>
(async () => {
  const app = document.getElementById("app");
  await canonWebStart("/app.wasm", app);
  const at = (type, el, x, y) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y }));
  const drag = (to) => {
    const knob = document.getElementById("knob").getBoundingClientRect();
    const x = knob.left + 5, y = knob.top + 5;
    at("pointerdown", document.getElementById("knob"), x, y);
    at("pointermove", window, to.left + 5, to.top + 5);
    at("pointerup", window, to.left + 5, to.top + 5);
    return document.getElementById("knob").textContent;
  };
  const elsewhere = drag({ left: 120, top: 60 });
  const lid = document.getElementById("lid").getBoundingClientRect();
  document.getElementById("out").textContent = [elsewhere.slice(0, 2), drag(lid)].join("|");
})();
</script>"#;

#[test]
fn web_data_msg_drop_sends_where_a_drag_ends() {
    let Some(answer) = in_browser("drop", DROP_SRC, DROP_PAGE, "/") else {
        eprintln!("skipping: chrome not found");
        return;
    };
    assert_eq!(answer, "M:|Dropped");
}
