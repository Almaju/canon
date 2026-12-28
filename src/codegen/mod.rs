//! Code generation: `canonc` compiles the program, and `wit-component` makes
//! the core module it answers a component.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;
mod tail;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;

use crate::ast::{Expr, Item};
use crate::library::Library;
use crate::loader::LoadResult;
use std::collections::{BTreeSet, HashMap};
use std::error::Error;
use wit_parser::Resolve;

/// What `loaded` compiles to: a component, that exports the interface of
/// `library` if it is one, or a web app's core module. `Err` when `canonc`
/// refuses what the checker accepts, which is a defect.
pub fn generate(loaded: &LoadResult, library: Option<&Library>) -> Result<Vec<u8>, String> {
    let resolve = crate::checker::wit(&loaded.module);
    if library.is_some_and(|library| library.exports.is_empty()) {
        let empty = wasm_encoder::Module::new().finish();
        return component(resolve, library, empty).map_err(|e| format!("{e:?}"));
    }
    let mut program = crate::checker::reachable(loaded);
    // A binding is known by its whole path, and what it moves is read in its
    // WIT, but for those of the library that `canonc` knows by their name.
    let wired = concat!(
        include_str!("../../canonc/src/flows/flowing.can"),
        include_str!("../../canonc/src/wired.can"),
    );
    let is_wired = |path: &str| {
        let name = path.split_once('#').map_or("", |(_, name)| name);
        path.starts_with("wasi:http/types@")
            || path.starts_with("wasi:") && wired.contains(&format!("\"{name}\""))
    };
    let paths: HashMap<u32, &str> = loaded
        .module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) => Some((f.span.piece, &f.extern_wasm.as_ref()?.path[..])),
            Item::TypeDef(_) => None,
        })
        .collect();
    let mut bindings = Vec::new();
    for item in &mut program.items {
        let Item::Function(f) = item else { continue };
        let Some(path) = paths.get(&f.span.piece) else {
            continue;
        };
        if let [Expr::StringLit { value, .. }] = &mut f.body.exprs[..] {
            if !(crate::loader::is_library(f.span.file) && is_wired(path)) {
                *value = path.to_string();
                bindings.push(format!(" {path}"));
            }
        }
    }
    // An export is a binding seen from the other side: what it takes and
    // gives, and the path of the function of the interface.
    for (piece, path) in library.iter().flat_map(|library| &library.exports) {
        let is_it = |item: &&Item| item.span().piece == *piece;
        let mut export = program.items.iter().find(is_it).cloned();
        if let Some(Item::Function(f)) = &mut export {
            f.body.exprs = vec![Expr::StringLit {
                value: path.clone(),
                span: f.span,
            }];
        }
        program.items.extend(export);
    }
    let interfaces = (!bindings.is_empty())
        .then(|| crate::checker::ruled::interfaces(resolve, &bindings))
        .flatten();
    let program = crate::packed::packed(&program).ok_or("not packed")?;
    let sheets = interfaces.iter().chain(library.map(|library| &library.wit));
    let question = sheets.fold(program, |question, text| {
        format!("{question}{}:{text}", text.len())
    });
    let hex = canonc::said("emitted", question).ok_or("trapped")?;
    if !hex.starts_with("0061736d") {
        return Err(hex);
    }
    let core: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()
        .ok_or("odd bytes")?;
    let core = tail::calls(&core);
    if crate::ast::find_web_entry(&loaded.module.items).is_some() {
        return Ok(core);
    }
    component(resolve, library, core).map_err(|e| format!("{e:?}"))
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
