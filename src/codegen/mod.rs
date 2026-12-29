//! Code generation: `canonc` compiles the program, and `wit-component` makes
//! the core module it answers a component.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;
mod tail;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;

use crate::ast::{FunctionDef, Item};
use crate::checker::ruled;
use crate::library::Library;
use crate::loader::LoadResult;
use crate::reading::sheets;
use std::collections::BTreeSet;
use std::error::Error;
use wit_parser::Resolve;

/// What `loaded` compiles to: a component, that exports the interface of
/// `library` if it is one, or a web app's core module. `Err` when `canonc`
/// refuses what the checker accepts, which is a defect.
pub fn generate(loaded: &LoadResult, library: Option<&Library>) -> Result<Vec<u8>, String> {
    let package = library.map_or("", |library| &library.package);
    let question = question(loaded, package);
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
    let examples = own.filter(|item| is_example(item));
    let labels = examples.map(|item| {
        let lines = loaded
            .examples
            .get(&item.at())
            .map_or("", |text| text)
            .lines();
        lines.map(str::trim).collect::<Vec<_>>().join(" ")
    });
    let labels: Vec<String> = labels.collect();
    let labels = sheets(labels.iter().map(String::as_str));
    let rest = [path, &labels, &loaded.shown];
    let question = asked(loaded, &rest);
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

/// What `canonc` is asked to compile `loaded`: its roster, the name of the
/// library it is, if it is one, and the WIT of what it binds.
pub fn question(loaded: &LoadResult, package: &str) -> String {
    asked(loaded, &[package])
}

/// The question on `loaded`, with `rest` between it and the WIT of what it
/// binds.
fn asked(loaded: &LoadResult, rest: &[&str]) -> String {
    let bindings = loaded.module.items.iter().filter_map(|item| match item {
        Item::Function(f) if !is_wired(f) => Some(&f.extern_wasm.as_ref()?.path),
        _ => None,
    });
    let bindings: Vec<String> = bindings.map(|path| format!(" {path}")).collect();
    let interfaces = ruled::interfaces(crate::checker::wit(&loaded.module), &bindings);
    loaded.roster.clone() + &sheets(rest.iter().copied()) + &sheets(interfaces.as_deref())
}

/// Whether `canonc` knows the binding `f` without its WIT.
pub(crate) fn is_wired(f: &FunctionDef) -> bool {
    let wired = concat!(
        include_str!("../../canonc/src/flows/flowing.can"),
        include_str!("../../canonc/src/wired.can"),
    );
    let path = f.extern_wasm.as_ref().map_or("", |external| &external.path);
    crate::loader::is_library(f.at.file)
        && path.split_once('#').is_some_and(|(home, name)| {
            home.starts_with("wasi:http/types@")
                || home.starts_with("wasi:") && wired.contains(&format!("\"{name}\""))
        })
}

fn is_example(item: &Item) -> bool {
    matches!(item, Item::Function(f) if f.sides().is_some())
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
