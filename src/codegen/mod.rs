//! Code generation, asked of `canonc`: the modules of a program, then the
//! component around them, once the WIT they name is at hand.

#[cfg(not(target_arch = "wasm32"))]
pub mod canonc;

#[cfg(target_arch = "wasm32")]
pub(crate) use crate::playground as canonc;

use crate::checker::ruled;
use crate::loader::LoadResult;
use crate::reading::{sheets, unbound};
use crate::wit;

/// A program: its component, or a web app's core module, and the world that a
/// component is of, written in WIT.
pub struct Built {
    pub bytes: Vec<u8>,
    pub wit: String,
}

/// What `loaded` compiles to: a component, that exports the interface of the
/// library `package` if it is one, or a web app's core module. `Err` when
/// `canonc` refuses what the checker accepts, which is a defect.
pub fn generate(loaded: &LoadResult, package: &str) -> Result<Built, String> {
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
    wrapped(loaded, &hex).map(|built| Some(built.bytes))
}

/// The program `emitted` holds: a module alone, or the modules of a component,
/// the interfaces they name and what `canonc` writes the rest of it from. It
/// links each component a package ships (`components/*.wasm`) that gives an
/// interface the program imports, so that no host has to; the rest are left out.
fn wrapped(loaded: &LoadResult, emitted: &str) -> Result<Built, String> {
    let [modules, homes, ports @ ..] = &unbound(emitted)[..] else {
        return Ok(Built {
            bytes: bytes(emitted)?,
            wit: String::new(),
        });
    };
    let mut shipped = Vec::new();
    for path in &loaded.components {
        let read = std::fs::read(path);
        shipped.push(read.map_err(|e| format!("could not read `{}`: {e}", path.display()))?);
    }
    let sealed: Vec<_> = shipped.iter().map(|bytes| wit::sealed(bytes)).collect();
    let question = sheets([&sheets(sealed.iter().map(String::as_str))[..]])
        + &sheets(ports.iter().copied())
        + &sheets(loaded.wit.naming(homes));
    let answer = canonc::said("wrapped", question).ok_or("trapped")?;
    if let Some(why) = answer.strip_prefix('!') {
        return Err(why.to_string());
    }
    let [rest, wit, linked] = unbound(&answer)[..] else {
        return Err("trapped".to_string());
    };
    let mut component = bytes(modules)?;
    for at in linked.split_whitespace() {
        let shipped = &shipped[at.parse::<usize>().map_err(|e| e.to_string())?];
        component.extend(wit::section(4, shipped));
    }
    component.extend(bytes(rest)?);
    Ok(Built {
        bytes: component,
        wit: wit.to_string(),
    })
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
