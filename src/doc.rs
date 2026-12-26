//! `canon doc` — the generated API reference
//! (docs/src/getting-started/building-and-running.md, § Doc).
//!
//! Canon has no comments, so there is no prose to extract: the reference
//! is the declarations, each as the source writes it. The page of a name
//! holds its definition, the passages that give it with their laws, the
//! passages that take it ("what can I do with a `Map`?") and the
//! package's examples that name it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CanonError;
use crate::loader::PRELUDE;
use crate::syntax::parser;
use crate::syntax::printer::{header, item as written};
use crate::syntax::tree::{Item, Node, Passage, Type};

// ── Model ───────────────────────────────────────────────────────────────────

/// A line of a `*_test.can` file, or a passage of one, as it is written.
struct ExampleDoc {
    /// The module its file stands beside: `map` for `map_test.can`.
    module: String,
    text: String,
}

/// Everything `canon doc` renders for one package.
pub struct Api {
    pub package: String,
    /// One per source file, the unit of navigation: its path under `src/`
    /// with the extension dropped (`time/date.can` → `time/date`).
    pub modules: Vec<String>,
    /// Every name with a page, and the modules that declare it.
    names: BTreeMap<String, BTreeSet<String>>,
    /// The types and the passages, each with its module.
    types: Vec<(String, Type)>,
    passages: Vec<(String, Passage)>,
    examples: Vec<ExampleDoc>,
}

impl Api {
    /// The names with a page, alphabetically: the package's whole
    /// reserved-name surface.
    pub fn type_names(&self) -> impl Iterator<Item = &String> {
        self.names.keys()
    }

    /// How many examples the package's tests hold.
    pub fn example_count(&self) -> usize {
        self.examples.len()
    }

    /// The definitions of `name`; two files may write the same one.
    fn definitions(&self, name: &str) -> impl Iterator<Item = String> {
        let own = self.types.iter().filter(|(_, t)| t.name == name);
        let own: BTreeSet<String> = own.map(|(_, t)| definition(t)).collect();
        own.into_iter()
    }

    /// Those of the passages that `keep` keeps.
    fn passages(&self, keep: impl Fn(&Passage) -> bool) -> Vec<&(String, Passage)> {
        self.passages.iter().filter(|(_, p)| keep(p)).collect()
    }

    /// The types that `name` is a case of.
    fn choices(&self, name: &str) -> impl Iterator<Item = &Type> {
        let name = name.to_string();
        { self.types.iter().map(|(_, t)| t) }.filter(move |t| cases(t).any(|case| case == name))
    }

    /// Whether `name` is a case and nothing else (`Empty` of `Map`), whose
    /// whole story is its type's.
    fn is_case(&self, name: &str) -> bool {
        self.definitions(name).next().is_none()
            && self.passages(|p| gives(p, name)).is_empty()
            && self.choices(name).next().is_some()
    }
}

fn definition(t: &Type) -> String {
    written(&Item::Type(t.clone()))
}

fn cases(t: &Type) -> impl Iterator<Item = &str> {
    t.cases().filter_map(Node::head)
}

fn gives(p: &Passage, name: &str) -> bool {
    p.answered().any(|n| n == name)
}

/// Whether `p` takes a `name`, or something made of it.
fn takes(p: &Passage, name: &str) -> bool {
    let mut found = false;
    for node in p.inputs.iter().chain(&p.world) {
        node.each(&mut |n| found |= n.head() == Some(name));
    }
    found
}

/// Build the API model for a package: every `.can` file under `root`,
/// read on its own and merged. A library has no entry, so the walk is the
/// whole package by definition.
///
/// Only `src/` is walked. `bindgen/` is derived and shadowed by `src/`,
/// the same rule the loader applies. A `*_test.can` file is not a
/// module: it holds the package's examples.
pub fn build(package: &str, root: &Path) -> Result<Api, (PathBuf, CanonError)> {
    let mut paths = Vec::new();
    collect_can_files(root, &mut paths);
    paths.sort();

    let mut api = Api {
        package: package.to_string(),
        modules: Vec::new(),
        names: BTreeMap::new(),
        types: Vec::new(),
        passages: Vec::new(),
        examples: Vec::new(),
    };
    // A case or a refusal that holds nothing is declared nowhere else, so
    // it is at home where it is named: known once every file is read.
    let mut named: Vec<(String, String)> = Vec::new();
    for path in paths {
        let module = module_path(root, &path);
        let source = fs::read_to_string(&path).map_err(|e| {
            let message = format!("could not read: {e}");
            let span = Default::default();
            (path.clone(), CanonError::CheckError { message, span })
        })?;
        let file = parser::parse(&source, 0).map_err(|err| (path, err))?;
        if let Some(module) = module.strip_suffix("_test") {
            let shown = file.items.iter().filter(|i| !matches!(i, Item::Type(_)));
            api.examples.extend(shown.map(|item| ExampleDoc {
                module: module.to_string(),
                text: written(item),
            }));
            continue;
        }
        for item in file.items {
            match item {
                Item::Type(t) => {
                    named.extend(cases(&t).map(|case| (case.to_string(), module.clone())));
                    let homes = api.names.entry(t.name.clone()).or_default();
                    homes.insert(module.clone());
                    api.types.push((module.clone(), t));
                }
                Item::Passage(p) => {
                    named.extend(p.answered().map(|name| (name.to_string(), module.clone())));
                    api.passages.push((module.clone(), p));
                }
                Item::Example(..) => {}
            }
        }
        api.modules.push(module);
    }
    for (name, module) in named {
        if api.definitions(&name).next().is_none() {
            api.names.entry(name).or_default().insert(module);
        }
    }
    api.passages
        .sort_by_cached_key(|(m, p)| (header(p), m.clone()));
    Ok(api)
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

/// `<root>/time/date.can` → `time/date`.
fn module_path(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    let s = rel.to_string_lossy().replace('\\', "/");
    s.strip_suffix(".can").unwrap_or(&s).to_string()
}

// ── HTML ────────────────────────────────────────────────────────────────────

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

/// `code` cut in pieces, each with whether it is a word of the code: one
/// in a text says nothing, unless a hole holds it.
fn pieces(code: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    // What is open around: a text, or a hole of one.
    let mut open: Vec<char> = Vec::new();
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        let in_text = open.last() == Some(&'"');
        let word = rest.find(|c: char| !c.is_alphanumeric());
        let len = match c {
            _ if c.is_alphanumeric() => word.unwrap_or(rest.len()),
            '\\' if in_text => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '{' if in_text && rest.starts_with("{{") => 2,
            _ => c.len_utf8(),
        };
        match (c, len) {
            ('"', _) if in_text => drop(open.pop()),
            ('"', _) | ('{', 1) => open.push(c),
            ('}', _) if !in_text => drop(open.pop()),
            _ => {}
        }
        out.push((&rest[..len], c.is_alphanumeric() && !in_text));
        rest = &rest[len..];
    }
    out
}

/// `code` for HTML, each name with a page linking to it.
fn linkify(code: &str, api: &Api, root: &str) -> String {
    let link = |(piece, is_word): (&str, bool)| match is_word && api.names.contains_key(piece) {
        true => format!("<a href=\"{root}type/{piece}.html\">{piece}</a>"),
        false => escape(piece),
    };
    pieces(code).into_iter().map(link).collect()
}

/// The page shell every page shares: the sidebar (module tree) and the
/// search box the flat index feeds. `site` is the path from the page to
/// the site index when the package is rendered as part of one.
fn page(api: &Api, root: &str, site: Option<&str>, title: &str, body: &str) -> String {
    let up = site
        .map(|s| format!("<a class=\"up\" href=\"{s}index.html\">&#8592; all packages</a>\n"))
        .unwrap_or_default();
    let mut nav = String::new();
    for m in &api.modules {
        nav.push_str(&format!(
            "<li><a href=\"{}module/{}.html\">{}</a></li>",
            root,
            m,
            escape(m)
        ));
    }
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
         <div class=\"sec\">Modules</div>\n<ul class=\"tree\">{nav}</ul>\n\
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
        nav = nav,
        body = body,
    )
}

/// A list of passages, each as `shown` writes it, its module alongside.
fn passage_list(
    api: &Api,
    root: &str,
    heading: &str,
    passages: &[&(String, Passage)],
    shown: impl Fn(&Passage) -> String,
) -> String {
    if passages.is_empty() {
        return String::new();
    }
    let mut out = format!("<h2>{heading}</h2>\n<ul class=\"decls\">");
    for (module, passage) in passages {
        out.push_str(&format!(
            "<li><code class=\"sig\">{}</code>\
             <span class=\"meta\"><a href=\"{root}module/{module}.html\">{}</a></span></li>",
            linkify(&shown(passage), api, root),
            escape(module)
        ));
    }
    out.push_str("</ul>\n");
    out
}

/// A passage with its laws: the code is the explanation.
fn whole(p: &Passage) -> String {
    written(&Item::Passage(p.clone()))
}

fn code_block(code: &str, api: &Api, root: &str) -> String {
    let code = linkify(code, api, root);
    format!("<pre class=\"def\"><code>{code}</code></pre>\n")
}

/// The examples that `keep` keeps, under their heading.
fn example_list(api: &Api, root: &str, keep: impl Fn(&ExampleDoc) -> bool) -> String {
    let kept = api.examples.iter().filter(|e| keep(e));
    let blocks: String = kept.map(|e| code_block(&e.text, api, root)).collect();
    match blocks.is_empty() {
        true => blocks,
        false => format!("<h2>Examples</h2>\n{blocks}"),
    }
}

fn type_page(api: &Api, site: Option<&str>, name: &str, modules: &BTreeSet<String>) -> String {
    let root = "../";
    let site = site.map(|s| format!("{root}{s}"));
    let modules: Vec<String> = modules
        .iter()
        .map(|m| format!("<a href=\"{}module/{}.html\">{}</a>", root, m, escape(m)))
        .collect();
    let mut body = format!(
        "<h1>{name}</h1>\n<p class=\"meta\">declared in {}</p>\n",
        modules.join(", ")
    );
    for choice in api.choices(name) {
        body.push_str(&format!(
            "<p class=\"meta\">a case of <a href=\"{root}type/{of}.html\">{of}</a></p>\n{}",
            code_block(&definition(choice), api, root),
            of = choice.name,
        ));
    }
    for definition in api.definitions(name) {
        body.push_str(&code_block(&definition, api, root));
    }
    let given = api.passages(|p| gives(p, name));
    body.push_str(&passage_list(api, root, "Given by", &given, whole));
    let taken = api.passages(|p| takes(p, name) && !gives(p, name));
    body.push_str(&passage_list(api, root, "Taken by", &taken, header));
    body.push_str(&example_list(api, root, |e| {
        pieces(&e.text).contains(&(name, true))
    }));
    page(api, root, site.as_deref(), name, &body)
}

/// What a file offers and how: its types, its passages with their laws,
/// and the examples beside it.
fn module_page(api: &Api, site: Option<&str>, module: &str) -> String {
    let depth = module.matches('/').count() + 1;
    let root = "../".repeat(depth);
    let site = site.map(|s| format!("{root}{s}"));
    let mut body = format!(
        "<h1><span class=\"kind\">module</span> {}</h1>\n",
        escape(module)
    );
    let types = api.types.iter().filter(|(m, _)| m == module);
    let types: Vec<String> = types.map(|(_, t)| definition(t)).collect();
    if !types.is_empty() {
        body.push_str("<h2>Types</h2>\n");
        body.push_str(&code_block(&types.join("\n"), api, &root));
    }
    let own = api.passages.iter().filter(|(m, _)| m == module);
    let own: Vec<_> = own.collect();
    body.push_str(&passage_list(api, &root, "Passages", &own, whole));
    body.push_str(&example_list(api, &root, |e| e.module == module));
    page(api, &root, site.as_deref(), module, &body)
}

/// The package at a glance: each name with its definition and the
/// passages that give it, a case folded into its type's line.
fn index_page(api: &Api, site: Option<&str>) -> String {
    let root = "";
    let mut body = format!(
        "<h1><span class=\"kind\">package</span> {}</h1>\n\
         <p class=\"meta\">{} types across {} modules, with {} examples from the \
         package's tests. Canon has no comments: each name is shown with its \
         definition and the passages that give it.</p>\n<p>{}</p>\n",
        escape(&api.package),
        api.names.len(),
        api.modules.len(),
        api.examples.len(),
        install(&api.package)
    );
    body.push_str("<h2>Types</h2>\n<ul class=\"types\">");
    for name in api.names.keys().filter(|name| !api.is_case(name)) {
        let given = api.passages(|p| gives(p, name));
        let lines = api.definitions(name);
        let lines: Vec<String> = lines.chain(given.iter().map(|(_, p)| header(p))).collect();
        body.push_str(&format!(
            "<li><a href=\"type/{name}.html\">{name}</a>\n<code class=\"sig\">{}</code></li>",
            linkify(&lines.join("\n"), api, root)
        ));
    }
    body.push_str("</ul>\n");
    page(api, root, site, &api.package, &body)
}

/// Dark-first, in the docs site's palette — the generated `canon`
/// reference is served under the docs deploy, so it has to look native
/// there. The light override keeps a standalone `canon doc` readable.
/// The Canon mark, the tab icon of every page (the landing page's).
const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='7' fill='%230a0a0a'/%3E%3Ctext x='16' y='22' font-family='ui-monospace,Menlo,monospace' font-size='17' font-weight='700' fill='%23e8a24b' text-anchor='middle'%3E*%3C/text%3E%3C/svg%3E";

const STYLE_CSS: &str = r#"/* generated by `canon doc`; do not edit */
:root {
  --bg: #0a0a0a; --panel: #0e0e0f; --fg: #ededed; --body: #c9c9cf;
  --dim: #63636b; --line: #1e1e21; --line-hi: #2c2c31; --accent: #e8a24b;
  --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, Roboto, Helvetica, Arial, sans-serif;
  --mono: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
}
@media (prefers-color-scheme: light) {
  :root {
    --bg: #fdfdfc; --panel: #f5f5f2; --fg: #16161a; --body: #33333a;
    --dim: #77777f; --line: #e4e4e0; --line-hi: #d4d4cf; --accent: #9a6a10;
  }
}
* { box-sizing: border-box; }
body {
  margin: 0; background: var(--bg); color: var(--body);
  font: 15px/1.7 var(--sans); -webkit-font-smoothing: antialiased;
  display: grid; grid-template-columns: 17rem minmax(0, 1fr);
}
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
code, .sig, pre { font-family: var(--mono); }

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
  font-family: var(--mono); font-size: 11px; font-weight: 500; letter-spacing: .14em;
  text-transform: uppercase; color: var(--accent); margin: 18px 0 5px; padding: 0 10px;
}
.tree, .results { list-style: none; margin: 0; padding: 0; }
.tree li, .results li { margin: 1px 0; }
.tree a, .results a {
  display: block; border-radius: 6px; padding: 5px 10px;
  color: var(--dim); font-size: 13.5px; word-break: break-all;
}
.tree a:hover, .results a:hover {
  color: var(--fg); background: rgba(127, 127, 127, .12); text-decoration: none;
}
.results { margin-top: 8px; max-height: 60vh; overflow-y: auto; }

.main { padding: 56px 40px 96px; max-width: 62rem; min-width: 0; }
h1 { font-size: 30px; font-weight: 700; letter-spacing: -.03em; margin: 0 0 .4em; color: var(--fg); }
h2 {
  font-family: var(--mono); font-size: 11px; font-weight: 500; letter-spacing: .14em;
  text-transform: uppercase; color: var(--accent); margin: 2.4em 0 .6em;
}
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
.types { list-style: none; margin: 0; padding: 0; }
.types .sig { display: block; }
.types > li { padding: 10px 2px; border-top: 1px solid var(--line); }
.types > li:first-child { border-top: 0; }

@media (max-width: 52rem) {
  body { grid-template-columns: 1fr; }
  .side {
    height: auto; position: static; border-right: 0;
    border-bottom: 1px solid var(--line); padding: 14px 12px;
  }
  .main { padding: 32px 22px 72px; }
  h1 { font-size: 26px; }
  .decls li, .index li { flex-direction: column; gap: 2px; }
}
"#;

/// The search index plus the ~30 lines that filter it. Names are
/// globally unique, so the index is a flat array and matching is a
/// substring test — no scoring, no disambiguation.
fn search_js(api: &Api) -> String {
    let names: Vec<String> = api.names.keys().map(|n| format!("\"{}\"", n)).collect();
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
    fs::write(out_dir.join("index.html"), index_page(api, site))?;
    let mut pages = 1;

    for (name, modules) in &api.names {
        fs::write(
            out_dir.join("type").join(format!("{}.html", name)),
            type_page(api, site, name, modules),
        )?;
        pages += 1;
    }
    for module in &api.modules {
        let path = out_dir.join("module").join(format!("{module}.html"));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, module_page(api, site, module))?;
        pages += 1;
    }
    Ok(pages)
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
            "<li><a href=\"{p}/index.html\">{p}</a> <span class=\"meta\">{t} type{ts}, {m} module{ms}</span> {i}</li>",
            p = escape(&api.package),
            i = install(&api.package),
            t = api.names.len(),
            ts = if api.names.len() == 1 { "" } else { "s" },
            m = api.modules.len(),
            ms = if api.modules.len() == 1 { "" } else { "s" },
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
         comments, so each reference is the declarations: every type, the passages that \
         give it, and those that take it.</p>\n\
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
                .keys()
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
