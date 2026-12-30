//! Code generation, asked of `canonc`: the modules of a program, then the
//! component around them, once the WIT they name is at hand.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;

use crate::checker::ruled;
use crate::loader::LoadResult;
use crate::reading::{sheets, unbound};

/// What `loaded` compiles to: a component, that exports the interface of the
/// library `package` if it is one, or a web app's core module. `Err` when
/// `canonc` refuses what the checker accepts, which is a defect.
pub fn generate(loaded: &LoadResult, package: &str) -> Result<Vec<u8>, String> {
    let question = question(loaded, package);
    wrapped(loaded, &canonc::said("emitted", question).ok_or("trapped")?)
}

/// The component that says of each test of `loaded`, the file at `path`,
/// whether it holds, or `None` if there is no test.
pub fn tests(loaded: &LoadResult, path: &str) -> Result<Option<Vec<u8>>, String> {
    let examples = loaded.stamped.own('x').into_iter();
    let labels = examples.map(|at| {
        let text = loaded.examples.get(&at);
        let lines = text.map_or("", |text| text).lines();
        lines.map(str::trim).collect::<Vec<_>>().join(" ")
    });
    let labels: Vec<String> = labels.collect();
    let labels = sheets(labels.iter().map(String::as_str));
    let rest = [path, &labels, &loaded.stamped.shown];
    let question = asked(loaded, &rest);
    let hex = canonc::said("rehearsed", question).ok_or("trapped")?;
    if hex.is_empty() {
        return Ok(None);
    }
    wrapped(loaded, &hex).map(Some)
}

/// The program `emitted` holds: a module alone, or the modules of a component,
/// the interfaces they name and what `canonc` writes the rest of it from.
fn wrapped(loaded: &LoadResult, emitted: &str) -> Result<Vec<u8>, String> {
    let [modules, homes, ports @ ..] = &unbound(emitted)[..] else {
        return bytes(emitted);
    };
    let (sections, shipments, wits) = crate::compose::shipped(&loaded.components, homes)?;
    let question = sheets([&shipments[..]])
        + &sheets(ports.iter().copied())
        + &sheets(
            wits.iter()
                .map(String::as_str)
                .chain(loaded.wit.naming(homes)),
        );
    let rest = canonc::said("wrapped", question).ok_or("trapped")?;
    Ok([bytes(modules)?, sections, bytes(&rest)?].concat())
}

/// The bytes that `hex` writes, or what is wrong.
fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()
        .ok_or_else(|| hex.rsplit_once('!').map_or(hex, |(_, why)| why).into())
}

/// What `canonc` is asked to compile `loaded`: its roster, the name of the
/// library it is, if it is one, and the WIT of what it binds.
pub fn question(loaded: &LoadResult, package: &str) -> String {
    asked(loaded, &[package])
}

/// The question on `loaded`, with `rest` between it and the WIT of what it
/// binds.
fn asked(loaded: &LoadResult, rest: &[&str]) -> String {
    let roster = &loaded.stamped.roster;
    roster.clone() + &sheets(rest.iter().copied()) + &sheets(ruled::bound(&loaded.wit, roster))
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
