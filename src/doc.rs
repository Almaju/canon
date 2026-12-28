//! `canon doc` — the generated guide to a package
//! (docs/src/getting-started/building-and-running.md, § Doc).
//!
//! `canonc` writes it (`canonc/src/guide/`), from the sources alone: this
//! file hands them over and puts the pages it answers in their shell.

use std::fs;
use std::path::{Path, PathBuf};

use crate::codegen::canonc::said;
use crate::loader::{bundled_package, PRELUDE};
use crate::reading::stretch;

/// What `canon doc` writes for one package.
pub struct Api {
    pub package: String,
    /// Every name with a page, alphabetically: the package's whole
    /// reserved-name surface.
    pub names: Vec<String>,
    /// What the sidebar lists, as the index and as a type's page link it.
    sides: [String; 2],
    /// Each page's path, without its extension, and what it says.
    pages: Vec<(String, String)>,
}

/// Read a package: every `.can` file under `root`, its `src/`, those of
/// the prelude for what its names are, and the README beside `root`, whose
/// programs give its names their values. `bindgen/` is derived and
/// shadowed by `src/`, the same rule the loader applies.
pub fn build(package: &str, root: &Path) -> Result<Api, String> {
    let mut sheets = vec![package.to_string()];
    let mut hand = |role: &str, place: &str, source: String| {
        sheets.extend([role.to_string(), place.to_string(), source]);
    };
    if package != PRELUDE {
        let library = bundled_package(PRELUDE).map_or(&[][..], |p| p.files);
        for file in library.iter().filter(|f| !f.path.contains('@')) {
            hand("library", file.path, file.written.to_string());
        }
    }
    let mut paths = Vec::new();
    collect_can_files(root, &mut paths);
    paths.sort();
    for path in paths {
        let place = path.to_string_lossy();
        let source = fs::read_to_string(&path).map_err(|e| format!("{place}: {e}"))?;
        let role = ["own", "test"][usize::from(place.ends_with("_test.can"))];
        hand(role, &place, source);
    }
    if let Ok(source) = fs::read_to_string(root.with_file_name("README.md")) {
        hand("readme", "README.md", source);
    }
    let handed = sheets.iter().map(|s| format!("{}:{s}", s.len())).collect();
    let answer = said("guide", handed).ok_or("canonc: trapped")?;
    if let Some(refusal) = answer.strip_prefix('!') {
        let (place, fault) = refusal.split_once(": ").unwrap_or_default();
        let (at, message) = fault.split_once(' ').unwrap_or_default();
        let source = fs::read_to_string(place).unwrap_or_default();
        let span = stretch(&source, at, 0);
        return Err(format!("{place}:{}:{}: {message}", span.line, span.column));
    }

    let mut rest = answer.as_str();
    let mut sheet = || {
        let (len, after) = rest.split_once(':')?;
        let (sheet, left) = after.split_at_checked(len.parse().ok()?)?;
        rest = left;
        Some(sheet.to_string())
    };
    let sides = [sheet().unwrap_or_default(), sheet().unwrap_or_default()];
    let pages: Vec<_> = std::iter::from_fn(|| Some((sheet()?, sheet()?))).collect();
    let names = pages
        .iter()
        .filter_map(|(path, _)| path.strip_prefix("type/"));
    Ok(Api {
        package: package.to_string(),
        names: names.map(str::to_string).collect(),
        sides,
        pages,
    })
}

fn collect_can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The page shell every page shares: the sidebar and the
/// search box the flat index feeds. `site` is the path from the page to
/// the site index when the package is rendered as part of one.
fn page(api: &Api, root: &str, site: Option<&str>, title: &str, body: &str) -> String {
    let up = site
        .map(|s| format!("<a class=\"up\" href=\"{s}index.html\">&#8592; all packages</a>\n"))
        .unwrap_or_default();
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{doctitle}</title>\n\
         <link rel=\"icon\" href=\"{FAVICON}\">\n\
         <link rel=\"stylesheet\" href=\"{root}style.css\">\n</head>\n<body>\n\
         <aside class=\"side\">\n{up}\
         <a class=\"brand\" href=\"{root}index.html\"><b>&#10033;</b> {pkg}</a>\n\
         <input class=\"search\" type=\"search\" placeholder=\"Search types…\" \
         aria-label=\"Search types\" autocomplete=\"off\">\n\
         <ul class=\"results\" hidden></ul>\n\
         {nav}\n\
         </aside>\n<main class=\"main\">{body}</main>\n\
         <script src=\"{root}search.js\"></script>\n</body>\n</html>\n",
        doctitle = if title == api.package {
            format!("{} · API reference", escape(title))
        } else {
            format!("{} · {} API", escape(title), escape(&api.package))
        },
        pkg = escape(&api.package),
        root = root,
        up = up,
        nav = api.sides[usize::from(!root.is_empty())],
        body = body,
    )
}

/// The Canon mark, the tab icon of every page (the landing page's).
const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='7' fill='%230a0a0a'/%3E%3Ctext x='16' y='22' font-family='ui-monospace,Menlo,monospace' font-size='17' font-weight='700' fill='%23e8a24b' text-anchor='middle'%3E*%3C/text%3E%3C/svg%3E";

const STYLE_CSS: &str = r#"/* generated by `canon doc`; do not edit */
:root {
  --bg: #0a0a0a; --panel: #0e0e0f; --fg: #ededed; --body: #c9c9cf;
  --dim: #63636b; --line: #1e1e21; --line-hi: #2c2c31; --accent: #e8a24b;
  --str: #8fbf7f; --no: #e5786d;
  --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, Roboto, Helvetica, Arial, sans-serif;
  --mono: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
}
@media (prefers-color-scheme: light) {
  :root {
    --bg: #fdfdfc; --panel: #f5f5f2; --fg: #16161a; --body: #33333a;
    --dim: #77777f; --line: #e4e4e0; --line-hi: #d4d4cf; --accent: #9a6a10;
    --str: #3d7a2e; --no: #b3372b;
  }
}
* { box-sizing: border-box; }
body {
  margin: 0; background: var(--bg); color: var(--body);
  font: 15px/1.7 var(--sans); -webkit-font-smoothing: antialiased; font-variant-ligatures: none;
  display: grid; grid-template-columns: 17rem minmax(0, 1fr);
}
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
code, .sig, pre { font-family: var(--mono); font-size: .92em; }
code { color: var(--fg); }
code i { font-style: normal; color: var(--str); }

.side {
  border-right: 1px solid var(--line); padding: 22px 14px 40px;
  height: 100vh; position: sticky; top: 0; overflow-y: auto; scrollbar-width: thin;
}
.brand {
  display: block; font-family: var(--mono); font-size: 15px; font-weight: 600;
  letter-spacing: .04em; color: var(--fg); padding: 4px 10px 16px;
}
.brand b { color: var(--accent); margin-right: .4em; }
.up { display: block; padding: 0 10px 8px; font-size: 12.5px; color: var(--dim); }
.search {
  width: 100%; background: var(--panel); color: var(--fg); border: 1px solid var(--line);
  border-radius: 7px; padding: 7px 10px; font: 13px/1.4 var(--sans); outline: none;
}
.search::placeholder { color: var(--dim); }
.search:focus { border-color: var(--accent); }
.sec {
  font: 600 12.5px/1.4 var(--sans); color: var(--accent); margin: 18px 0 5px; padding: 0 10px;
}
.tree, .results { list-style: none; margin: 0; padding: 0; }
.tree li, .results li { margin: 1px 0; }
.tree a, .results a {
  display: block; border-radius: 6px; padding: 5px 10px;
  color: var(--dim); font-size: 13px; word-break: break-all;
}
.tree a:hover, .results a:hover {
  color: var(--fg); background: rgba(127, 127, 127, .12); text-decoration: none;
}
.results { margin-top: 8px; max-height: 60vh; overflow-y: auto; }

.main { padding: 56px 40px 96px; max-width: 62rem; min-width: 0; }
h1 { font-size: 30px; font-weight: 700; letter-spacing: -.03em; margin: 0 0 .4em; color: var(--fg); }
h2 { font: 600 21px/1.3 var(--sans); letter-spacing: -.01em; color: var(--fg); margin: 2.2em 0 .7em; }
h4 { font: 600 13px var(--sans); color: var(--dim); margin: 18px 0 6px; }
.kind { color: var(--dim); font-weight: 400; }
.meta { color: var(--dim); font-size: 13px; }

.def {
  margin: 1.4em 0; padding: 16px 20px; border: 1px solid var(--line-hi); border-radius: 12px;
  background: var(--panel); overflow-x: auto;
}
.def code { color: var(--fg); font-size: 13.5px; }
.decls, .index { list-style: none; margin: 0; padding: 0; }
.decls li, .index li {
  padding: 9px 2px; border-top: 1px solid var(--line);
  display: flex; gap: 1.5rem; justify-content: space-between; align-items: baseline;
}
.decls li:first-child, .index li:first-child { border-top: 0; }
.sig { color: var(--fg); font-size: 13.5px; white-space: pre-wrap; }

.way { display: grid; grid-template-columns: repeat(auto-fit, minmax(17rem, 1fr)); gap: 14px; margin: 22px 0; }
.way div {
  background: var(--panel); border: 1px solid var(--line-hi); border-radius: 12px; padding: 14px 10px;
}
.way h2 { font: 600 14px var(--sans); letter-spacing: 0; margin: 0 8px 8px; }
.way a {
  display: flex; flex-wrap: wrap; gap: 6px; align-items: center;
  padding: 6px 8px; border-radius: 7px; font: 13.5px var(--mono); color: var(--body);
}
.way a:hover { background: rgba(127, 127, 127, .12); text-decoration: none; }
.way span + span::before { content: "& "; color: var(--dim); }
.way b { color: var(--dim); font-weight: 400; }
.way strong { color: var(--accent); font-weight: 600; }

.card { border-top: 1px solid var(--line-hi); padding: 22px 0 14px; scroll-margin-top: 10px; }
.card h3 { font-size: 17px; margin: 0; display: flex; flex-wrap: wrap; gap: 6px 14px; align-items: center; }
.card .def { margin: 0 0 10px; padding: 12px 16px; }
.say { font-size: 16.5px; color: var(--fg); margin: .5em 0 1em; max-width: 44rem; }
.fact { color: var(--fg); }
.tag {
  font: 500 12.5px var(--sans); color: var(--dim); white-space: nowrap;
  border: 1px solid var(--line-hi); border-radius: 99px; padding: 2px 10px;
}
.tag code { color: var(--accent); }
dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 4px 18px; margin: 8px 0; font-size: 14.5px; }
dd { margin: 0; }
.scroll { overflow-x: auto; }
table { border-collapse: collapse; font-size: 14px; min-width: 60%; }
td, th { padding: 7px 22px 7px 0; border-bottom: 1px solid var(--line); text-align: left; vertical-align: top; }
th { font: 500 13px var(--sans); color: var(--dim); }
.no td:last-child, .no td:last-child :is(code, a) { color: var(--no); }
details { margin: 12px 0; }
summary { cursor: pointer; color: var(--dim); font-size: 13.5px; }
.leads { list-style: none; margin: 0; padding: 0; }
.leads li {
  display: grid; grid-template-columns: 11rem minmax(0, 1fr); gap: 4px 18px;
  padding: 8px 0; border-top: 1px solid var(--line);
}
.leads .tag { margin-left: 8px; }

@media (max-width: 52rem) {
  body { grid-template-columns: 1fr; }
  .side {
    height: auto; position: static; border-right: 0;
    border-bottom: 1px solid var(--line); padding: 14px 12px;
  }
  .main { padding: 32px 22px 72px; }
  h1 { font-size: 26px; }
  dl, .leads li { grid-template-columns: minmax(0, 1fr); }
  dd { margin-bottom: 8px; }
  .side .sec, .side .tree { display: none; }
  .decls li, .index li { flex-direction: column; gap: 2px; }
}
"#;

/// The search index plus the ~30 lines that filter it. Names are
/// globally unique, so the index is a flat array and matching is a
/// substring test — no scoring, no disambiguation.
fn search_js(api: &Api) -> String {
    let names: Vec<String> = api.names.iter().map(|n| format!("\"{}\"", n)).collect();
    format!(
        r#""use strict";
// generated by `canon doc`; do not edit
(function () {{
  const NAMES = [{names}];
  const root = document.currentScript.src.replace(/search\.js$/, "");
  const box = document.querySelector(".search");
  const out = document.querySelector(".results");
  if (!box || !out) return;
  box.addEventListener("input", function () {{
    const q = box.value.trim().toLowerCase();
    if (!q) {{ out.hidden = true; out.innerHTML = ""; return; }}
    const hits = NAMES.filter((n) => n.toLowerCase().includes(q)).slice(0, 40);
    out.innerHTML = hits
      .map((n) => `<li><a href="${{root}}type/${{n}}.html">${{n}}</a></li>`)
      .join("");
    out.hidden = hits.length === 0;
  }});
}})();
"#,
        names = names.join(", ")
    )
}

/// How a program gets `package`: the prelude is always there, any
/// other package is one `canon add` away.
fn install(package: &str) -> String {
    if package == PRELUDE {
        "<span class=\"meta\">the prelude — every program has it</span>".to_string()
    } else {
        format!("<code class=\"sig\">canon add {}</code>", escape(package))
    }
}

/// Render `api` into `out_dir`, returning the number of pages written.
pub fn render(api: &Api, out_dir: &Path) -> std::io::Result<usize> {
    // A stale page for a since-deleted type would linger and stay
    // reachable by URL, so the tree is rebuilt from empty.
    if out_dir.exists() {
        fs::remove_dir_all(out_dir)?;
    }
    render_into(api, out_dir, None)
}

fn render_into(api: &Api, out_dir: &Path, site: Option<&str>) -> std::io::Result<usize> {
    fs::create_dir_all(out_dir.join("type"))?;
    fs::write(out_dir.join("style.css"), STYLE_CSS)?;
    fs::write(out_dir.join("search.js"), search_js(api))?;
    for (path, body) in &api.pages {
        let (root, title) = match path.strip_prefix("type/") {
            Some(name) => ("../", name),
            None => ("", api.package.as_str()),
        };
        let site = site.map(|s| format!("{root}{s}"));
        let html = page(api, root, site.as_deref(), title, body);
        fs::write(out_dir.join(format!("{path}.html")), html)?;
    }
    Ok(api.pages.len())
}

/// Render several packages as one site: each under `<out_dir>/<name>/`
/// with a link back up, and an index listing them. Returns the number
/// of pages written.
pub fn render_site(apis: &[Api], out_dir: &Path) -> std::io::Result<usize> {
    if out_dir.exists() {
        fs::remove_dir_all(out_dir)?;
    }
    fs::create_dir_all(out_dir)?;
    let mut pages = 1;
    for api in apis {
        let up = "../".repeat(api.package.matches('/').count() + 1);
        pages += render_into(api, &out_dir.join(&api.package), Some(&up))?;
    }
    fs::write(out_dir.join("style.css"), STYLE_CSS)?;
    fs::write(out_dir.join("search.js"), site_search_js(apis))?;
    fs::write(out_dir.join("index.html"), site_index_page(apis))?;
    Ok(pages)
}

/// The site index: every package with its size, and the search over
/// all of their types.
fn site_index_page(apis: &[Api]) -> String {
    let mut list = String::new();
    for api in apis {
        list.push_str(&format!(
            "<li><a href=\"{p}/index.html\">{p}</a> <span class=\"meta\">{t} type{ts}</span> {i}</li>",
            p = escape(&api.package),
            i = install(&api.package),
            t = api.names.len(),
            ts = if api.names.len() == 1 { "" } else { "s" },
        ));
    }
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>API reference</title>\n\
         <link rel=\"icon\" href=\"{FAVICON}\">\n\
         <link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n\
         <aside class=\"side\">\n\
         <a class=\"brand\" href=\"index.html\"><b>&#10033;</b> packages</a>\n\
         <input class=\"search\" type=\"search\" placeholder=\"Search types…\" \
         aria-label=\"Search types\" autocomplete=\"off\">\n\
         <ul class=\"results\" hidden></ul>\n\
         <div class=\"sec\">Packages</div>\n<ul class=\"tree\">{tree}</ul>\n\
         </aside>\n<main class=\"main\">\
         <h1><span class=\"kind\">packages</span> canon</h1>\n\
         <p class=\"meta\">The prelude and the packages that ship beside it. Canon has no \
         comments: each guide is read from the declarations, the laws and the examples.</p>\n\
         <h2>Packages</h2>\n<ul class=\"index\">{list}</ul>\n\
         </main>\n<script src=\"search.js\"></script>\n</body>\n</html>\n",
        tree = apis
            .iter()
            .map(|a| format!(
                "<li><a href=\"{p}/index.html\">{p}</a></li>",
                p = escape(&a.package)
            ))
            .collect::<String>(),
        list = list,
    )
}

/// The site-wide search index: `[package, type]` pairs, matched on the
/// type name and shown with the package they belong to.
fn site_search_js(apis: &[Api]) -> String {
    let entries: Vec<String> = apis
        .iter()
        .flat_map(|a| {
            a.names
                .iter()
                .map(move |n| format!("[\"{}\", \"{}\"]", a.package, n))
        })
        .collect();
    format!(
        r#""use strict";
// generated by `canon doc`; do not edit
(function () {{
  const ENTRIES = [{entries}];
  const root = document.currentScript.src.replace(/search\.js$/, "");
  const box = document.querySelector(".search");
  const out = document.querySelector(".results");
  if (!box || !out) return;
  box.addEventListener("input", function () {{
    const q = box.value.trim().toLowerCase();
    if (!q) {{ out.hidden = true; out.innerHTML = ""; return; }}
    const hits = ENTRIES.filter(([, n]) => n.toLowerCase().includes(q)).slice(0, 40);
    out.innerHTML = hits
      .map(([p, n]) => `<li><a href="${{root}}${{p}}/type/${{n}}.html">${{n}} <span class="meta">${{p}}</span></a></li>`)
      .join("");
    out.hidden = hits.length === 0;
  }});
}})();
"#,
        entries = entries.join(", ")
    )
}
