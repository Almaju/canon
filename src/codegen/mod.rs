//! Code generation: `canonc` compiles the program, and `wit-component` makes
//! the core module it answers a component.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;
mod tail;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;

use crate::ast::{Expr, FunctionDef, Ident, Item, TypeDef, TypeExpr};
use crate::checker::ruled;
use crate::library::Library;
use crate::loader::LoadResult;
use crate::packed::packed_items;
use std::collections::BTreeSet;
use std::error::Error;
use wit_parser::Resolve;

/// What `loaded` compiles to: a component, that exports the interface of
/// `library` if it is one, or a web app's core module. `Err` when `canonc`
/// refuses what the checker accepts, which is a defect.
pub fn generate(loaded: &LoadResult, library: Option<&Library>) -> Result<Vec<u8>, String> {
    let package = library.map_or("", |library| &library.package);
    let question = question(loaded, package).ok_or("not packed")?;
    let core = core(&canonc::said("emitted", question).ok_or("trapped")?)?;
    if crate::ast::is_page(&loaded.module.items) {
        return Ok(core);
    }
    component(crate::checker::wit(&loaded.module), library, core).map_err(|e| format!("{e:?}"))
}

/// The component that says of each test of `loaded`, the file at `path`,
/// whether it holds, or `None` if there is no test.
pub fn tests(loaded: &LoadResult, path: &str) -> Result<Option<Vec<u8>>, String> {
    let own = loaded.module.items[loaded.entry_items_start..].iter();
    let examples: Vec<_> = own
        .filter_map(|item| match item {
            Item::Function(f) if is_example(item) => {
                Some(Item::Function(ruled::written(f.clone())))
            }
            _ => None,
        })
        .collect();
    let labels = examples.iter().map(|item| {
        let lines = loaded.written(&item.span()).unwrap_or_default().lines();
        lines.map(str::trim).collect::<Vec<_>>().join(" ")
    });
    let rest = [
        path.to_string(),
        crate::checker::capabilities(&loaded.module.items),
        packed_items(&examples).ok_or("not packed")?,
        sheets(labels),
        loaded.shown.clone(),
    ];
    let question = asked(loaded, rest).ok_or("not packed")?;
    let hex = canonc::said("rehearsed", question).ok_or("trapped")?;
    if hex.is_empty() {
        return Ok(None);
    }
    let bytes = component(crate::checker::wit(&loaded.module), None, core(&hex)?);
    bytes.map(Some).map_err(|e| format!("{e:?}"))
}

/// The core module that `hex` writes, or what is wrong.
fn core(hex: &str) -> Result<Vec<u8>, String> {
    if hex.is_empty() {
        return Ok(wasm_encoder::Module::new().finish());
    }
    if !hex.starts_with("0061736d") {
        return Err(hex.to_string());
    }
    let core: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()
        .ok_or("odd bytes")?;
    Ok(tail::calls(&core))
}

/// What `canonc` is asked to compile `loaded`: what its files take from
/// elsewhere, what they declare, the name of the library they are, if they are
/// one, and the WIT of what they bind.
pub fn question(loaded: &LoadResult, package: &str) -> Option<String> {
    asked(loaded, [package.to_string()])
}

/// The question on `loaded`, with `rest` between its items and the WIT of
/// what they bind.
fn asked<const N: usize>(loaded: &LoadResult, rest: [String; N]) -> Option<String> {
    let mut bindings = Vec::new();
    let (imported, own) = loaded.module.items.split_at(loaded.entry_items_start);
    let imported = compiled(imported, &mut bindings);
    let own = compiled(own, &mut bindings);
    let interfaces = (!bindings.is_empty())
        .then(|| ruled::interfaces(crate::checker::wit(&loaded.module), &bindings))
        .flatten();
    let items = [packed_items(&imported)?, packed_items(&own)?];
    Some(sheets(items.into_iter().chain(rest).chain(interfaces)))
}

fn sheets(texts: impl Iterator<Item = String>) -> String {
    texts.map(|text| format!("{}:{text}", text.len())).collect()
}

fn is_example(item: &Item) -> bool {
    matches!(item, Item::Function(f) if f.sides().is_some())
}

/// `items` as `canonc` compiles them, without the examples. `bindings` takes the path of each whose WIT it reads.
fn compiled(items: &[Item], bindings: &mut Vec<String>) -> Vec<Item> {
    let mut out = Vec::new();
    let is_run = |item: &&Item| !crate::stamped::is_schema(item) && !is_example(item);
    for item in items.iter().filter(is_run) {
        match item.clone() {
            Item::Function(f) if f.extern_wasm.is_some() => out.push(bound(f, bindings)),
            Item::Function(f) => out.push(Item::Function(ruled::written(f))),
            item => out.push(item),
        }
    }
    out
}

/// The binding `f`: it holds the path of what it binds, whose WIT says what
/// moves, or its name alone (`#now`) when `canonc` knows it by that. What HTTP asks of
/// its own resources is the type of a function.
fn bound(mut f: FunctionDef, bindings: &mut Vec<String>) -> Item {
    let path = f.extern_wasm.as_ref().map_or("", |external| &external.path);
    let path = path.to_string();
    let is_library = crate::loader::is_library(f.span.file);
    if is_library && path.starts_with("wasi:http/types@") {
        return Item::TypeDef(TypeDef {
            name: f.name,
            generic_params: Vec::new(),
            body: TypeExpr::Function {
                generic_params: Vec::new(),
                params: f.params,
                return_ty: Box::new(f.return_ty),
                span: f.span,
            },
            function: false,
            span: f.span,
        });
    }
    let wired = concat!(
        include_str!("../../canonc/src/flows/flowing.can"),
        include_str!("../../canonc/src/wired.can"),
    );
    match path.split_once('#') {
        Some((home, name))
            if is_library
                && home.starts_with("wasi:")
                && wired.contains(&format!("\"{name}\"")) =>
        {
            hold(&mut f, &format!("#{name}"))
        }
        _ => {
            hold(&mut f, &path);
            bindings.push(format!(" {path}"));
        }
    }
    Item::Function(ruled::written(f))
}

/// Makes `path` all that `f` holds: a word that no source can write.
fn hold(f: &mut FunctionDef, path: &str) {
    f.body.exprs = vec![Expr::Ident(Ident {
        name: path.to_string(),
        span: f.span,
    })];
}

/// `core` made the component of the world that its imports and its exports
/// name.
fn component(
    resolve: &Resolve,
    library: Option<&Library>,
    mut core: Vec<u8>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut lines = BTreeSet::new();
    for payload in wasmparser::Parser::new(0).parse_all(&core) {
        match payload? {
            wasmparser::Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let module = import?.module;
                    if module != "$root" && !module.starts_with("[export]") {
                        lines.insert(format!("import {module};"));
                    }
                }
            }
            wasmparser::Payload::ExportSection(section) => {
                for export in section {
                    let name = export?.name;
                    if let Some((interface, _)) = name.split_once('#') {
                        let interface = interface.trim_start_matches("[callback]");
                        let interface = interface.trim_start_matches("[async-lift]");
                        lines.insert(format!("export {interface};"));
                    }
                }
            }
            _ => {}
        }
    }
    let mut resolve = resolve.clone();
    if let Some(library) = library {
        resolve.push_source("library.wit", &library.wit)?;
    }
    let lines: Vec<String> = lines.into_iter().collect();
    let world = format!(
        "package program:program;\nworld program {{ {} }}",
        lines.join(" ")
    );
    let package = resolve.push_source("program.wit", &world)?;
    let world = resolve.select_world(&[package], None)?;
    let encoding = wit_component::StringEncoding::UTF8;
    wit_component::embed_component_metadata(&mut core, &resolve, world, encoding, false)?;
    Ok(wit_component::ComponentEncoder::default()
        .validate(true)
        .module(&core)?
        .encode()?)
}

/// The WIT world `component` implements, read back from its bytes —
/// what `canon build` writes beside the `.wasm`, after any component a
/// package ships is linked in.
pub fn generate_wit(component: &[u8]) -> String {
    let decoded = wit_component::decode(component).expect("a component codegen built decodes");
    let resolve = decoded.resolve();
    // A library's own interface prints beside the world exporting it.
    let own: Vec<_> = resolve
        .packages
        .iter()
        .filter(|(_, p)| p.name.namespace == "canon")
        .map(|(id, _)| id)
        .collect();
    let mut printer = wit_component::WitPrinter::default();
    printer
        .print(resolve, decoded.package(), &own)
        .expect("print the component's world");
    printer.output.to_string()
}

/// The vendored WASI, each package after the ones it names.
const WIT_WASI_CLOCKS: &str = include_str!("../../packages/canon/wit/wasi/clocks.wit");
const WIT_WASI_FILESYSTEM: &str = include_str!("../../packages/canon/wit/wasi/filesystem.wit");
const WIT_WASI_SOCKETS: &str = include_str!("../../packages/canon/wit/wasi/sockets.wit");
const WIT_WASI_CLI: &str = include_str!("../../packages/canon/wit/wasi/cli.wit");
const WIT_WASI_RANDOM: &str = include_str!("../../packages/canon/wit/wasi/random.wit");
const WIT_WASI_HTTP: &str = include_str!("../../packages/canon/wit/wasi/http.wit");

/// The vendored WASI WIT packages, parsed once: what a binding names where
/// its project has none of its own.
pub fn vendored_resolve() -> &'static wit_parser::Resolve {
    static RESOLVE: std::sync::OnceLock<wit_parser::Resolve> = std::sync::OnceLock::new();
    RESOLVE.get_or_init(|| {
        let mut resolve = wit_parser::Resolve::default();
        for (name, source) in [
            ("clocks.wit", WIT_WASI_CLOCKS),
            ("filesystem.wit", WIT_WASI_FILESYSTEM),
            ("sockets.wit", WIT_WASI_SOCKETS),
            ("random.wit", WIT_WASI_RANDOM),
            ("cli.wit", WIT_WASI_CLI),
            ("http.wit", WIT_WASI_HTTP),
        ] {
            resolve
                .push_source(name, source)
                .unwrap_or_else(|e| panic!("vendored {name} does not parse: {e:?}"));
        }
        resolve
    })
}
