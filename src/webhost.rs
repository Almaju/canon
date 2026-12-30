//! The browser side of the web target (docs/src/reference/web-target.md).
//!
//! A web-app program (the `init`/`update`/`view` triple) compiles to a
//! self-contained core module; this module supplies everything around
//! it: the JS host that drives the Elm loop in the browser, the
//! `index.html` shell, a bundle writer for `canon build`, and what
//! `canon run` serves.
//!
//! The JS host is deliberately minimal — no virtual DOM, no diffing.
//! `view` returns the whole page as an HTML string on every update, and
//! the host changes only the nodes that differ from the previous render.
//! Events are declarative:
//!
//!   - `data-msg="Increment"` on any element — clicking it sends the
//!     string to `update`.
//!   - `data-msg-form="Add:"` on a `<form>` — submitting sends the
//!     prefix + the first input's value, then clears the input.
//!   - `data-msg-input="SetFilter:"` on an input/select/textarea — each
//!     `input` (a keystroke, a pick) sends the prefix + the current value.
//!   - `data-fetch="URL"` + `data-fetch-msg="Loaded:"` — clicking
//!     GETs the URL and sends prefix + response body. On a `<form>`,
//!     submitting POSTs its fields as `text/plain` (`name=value\r\n`
//!     each, as the browser encodes them) instead. This is the
//!     host-mediated effect that lets a (pure) web app talk to a
//!     Canon backend without any guest-side fetch import.
//!   - `data-load="URL"` (+ `data-fetch-msg`) — GETs the URL when it
//!     first appears in a render, with no click. A URL the previous
//!     render already held is not fetched again, so the view reloads
//!     by changing the URL. Responses are not persisted. With
//!     `data-every="MS"` beside it, the URL is fetched again every MS
//!     milliseconds for as long as it stays in the render.
//!   - `data-saved="key"` (+ `data-fetch-msg`) — sends the value
//!     `localStorage` holds under the key when it first appears in a
//!     render (nothing when unset); `data-save="key"` beside
//!     `data-value="v"` writes it. Neither is persisted in the log.
//!   - `data-msg-drag="Moved:"` on any element — dragging it (past
//!     3px) sends, at each move, the prefix + where the element now
//!     sits in its offset parent, `x,y` in the parent's CSS pixels.
//!     The click that ends a drag is swallowed.
//!   - `data-msg-drop="Wired"` on any element — a drag released over
//!     it sends the string.
//!   - `data-msg-frame="frame"` on any element — while it is in the
//!     render, every animation frame sends the prefix + the frame as
//!     JSON, `{"elapsed":16,"held":["ArrowLeft"]}`: milliseconds since
//!     the previous frame and the keys held. Not persisted.
//!   - `data-msg-escape="Close"` on any element — pressing Escape
//!     sends the string; with several in the render, the last one's.
//!   - `data-nav="Url:"` on an `<a href>` — clicking pushes the href
//!     onto the browser history without a reload and sends prefix +
//!     the path. On boot and on Back/Forward the host sends the same
//!     message for the current path, with the prefix of the first
//!     `data-nav` in the page.
//!
//!   - a click on an `<a href="…/page.md">` (a relative link ending in
//!     `.md`, as the Markdown renderer emits for a cross-reference) is
//!     intercepted and sent as `Nav:<basename>` — so a docs app can
//!     route its own internal links with no per-link markup. Absolute
//!     (`http(s)://`) links are left alone.
//!
//!   An app whose update reads JSON (`Model * Json => Model`, exported
//!   as `update-json`) gets prefix and value as `{"prefix":"value"}`
//!   instead of joined, and `Nav:<page>` as `{"nav":"<page>"}`.
//!
//! ## Persistence
//!
//! The host can persist app state to `localStorage`. Because a Canon
//! web app's `Model` is a pure fold over messages (`update`), the host
//! never has to serialize the opaque model: it records the *message
//! log* and, on the next load, replays it through `update` to rebuild
//! the exact same model. Enabled by passing a storage key as the third
//! argument to `canonWebStart` — the generated `index.html` keys it by
//! the app's stem, so `canon run`/`canon build` apps persist by
//! default with no guest-side `localStorage` import.

use std::path::Path;

/// The JS host, embedded in the compiler binary and written next to
/// the compiled `.wasm` by `canon build` (or served by `canon run`).
pub const CANON_WEB_JS: &str = include_str!("canon-web.js");

/// Renders the `index.html` shell for an app whose wasm file is
/// `<stem>.wasm`.
pub fn index_html(stem: &str) -> String {
    format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{stem}</title>
</head>
<body>
<div id="app"></div>
<script src="canon-web.js"></script>
<script>canonWebStart("{stem}.wasm", document.getElementById("app"), "canon:{stem}");</script>
</body>
</html>
"#
    )
}

/// Writes the three-file bundle (`<stem>.wasm`, `canon-web.js`,
/// `index.html`) into `dir`. All three are derived artifacts and are
/// overwritten unconditionally.
pub fn write_bundle(dir: &Path, stem: &str, wasm: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(format!("{stem}.wasm")), wasm)?;
    std::fs::write(dir.join("canon-web.js"), CANON_WEB_JS)?;
    std::fs::write(dir.join("index.html"), index_html(stem))?;
    Ok(())
}

/// The in-memory web bundle keyed by request path — the four paths the
/// frontend owns (`/`, `/index.html`, `/canon-web.js`, `/<stem>.wasm`).
///
/// `serve` resolves against `dir` too, so a local preview sees
/// what a static host would: the docs site's enhancement scripts, the
/// browser build of the compiler, the `canon doc` reference — and an
/// `index.html` a build step has edited, which is how the docs site
/// injects those scripts. Only the two artifacts `canon run` compiles
/// fresh (`canon-web.js` and the wasm) refuse to come from disk, where
/// an earlier `canon build` may have left an older copy.
///
/// In a fullstack package a miss belongs to the backend component.
pub struct WebAssets {
    html: String,
    wasm_path: String,
    wasm: Vec<u8>,
    dir: Option<std::path::PathBuf>,
}

impl WebAssets {
    pub fn new(stem: &str, wasm: Vec<u8>) -> Self {
        WebAssets {
            html: index_html(stem),
            wasm_path: format!("/{stem}.wasm"),
            wasm,
            dir: None,
        }
    }

    /// Serve unmatched paths from `dir`.
    pub fn with_dir(mut self, dir: &Path) -> Self {
        self.dir = dir.canonicalize().ok();
        self
    }

    /// A file under `dir` matching `path`, if the bundle didn't own it.
    /// A directory resolves to its `index.html`. Escaping `dir` —
    /// whether by `..` or through a symlink — resolves to nothing:
    /// the canonicalized target has to stay inside.
    fn file(&self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        let dir = self.dir.as_ref()?;
        let mut target = dir.join(path.trim_start_matches('/')).canonicalize().ok()?;
        if !target.starts_with(dir) {
            return None;
        }
        if target.is_dir() {
            target = target.join("index.html");
        }
        let mime = match target.extension().and_then(|e| e.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("js") => "application/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("json") => "application/json; charset=utf-8",
            Some("svg") => "image/svg+xml",
            Some("wasm") => "application/wasm",
            _ => "application/octet-stream",
        };
        Some((mime, std::fs::read(target).ok()?))
    }

    /// Resolves a request path to `(mime, body)` when the bundle owns it.
    pub fn get(&self, path: &str) -> Option<(&'static str, &[u8])> {
        match path {
            "/" | "/index.html" => Some(("text/html; charset=utf-8", self.html.as_bytes())),
            _ => self.generated(path),
        }
    }

    /// What a web app with no server answers for `path`: a generated artifact, else
    /// a file under `dir`, else the generated `index.html`.
    pub fn serve(&self, path: &str) -> Option<(&'static str, std::borrow::Cow<'_, [u8]>)> {
        if let Some((mime, body)) = self.generated(path) {
            return Some((mime, body.into()));
        }
        if let Some((mime, body)) = self.file(path) {
            return Some((mime, body.into()));
        }
        self.get(path).map(|(mime, body)| (mime, body.into()))
    }

    /// The two artifacts this run compiled. Disk never overrides them.
    fn generated(&self, path: &str) -> Option<(&'static str, &[u8])> {
        match path {
            "/canon-web.js" => Some((
                "application/javascript; charset=utf-8",
                CANON_WEB_JS.as_bytes(),
            )),
            p if p == self.wasm_path => Some(("application/wasm", &self.wasm)),
            _ => None,
        }
    }
}
