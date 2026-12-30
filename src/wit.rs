//! The WIT files that bindings name, for `canonc` to read
//! (`canonc/src/interfaces/`).

use std::fs;
use std::path::{Path, PathBuf};

/// The vendored WASI.
const WASI: [&str; 6] = [
    include_str!("../packages/canon/wit/wasi/cli.wit"),
    include_str!("../packages/canon/wit/wasi/clocks.wit"),
    include_str!("../packages/canon/wit/wasi/filesystem.wit"),
    include_str!("../packages/canon/wit/wasi/http.wit"),
    include_str!("../packages/canon/wit/wasi/random.wit"),
    include_str!("../packages/canon/wit/wasi/sockets.wit"),
];

/// Texts of WIT, a file each.
#[derive(Clone)]
pub struct Wit(pub Vec<String>);

impl Wit {
    /// What a binding names where its project has no WIT of its own.
    pub fn vendored() -> Wit {
        Wit(WASI.map(str::to_string).to_vec())
    }

    /// The files of the packages that `asked` names, and of those they use.
    pub fn naming(&self, asked: &str) -> Vec<&str> {
        let mut left: Vec<&str> = self.0.iter().map(String::as_str).collect();
        let mut found = Vec::new();
        let mut asked = asked.to_string();
        loop {
            let is_asked =
                |text: &&str| packages(text).any(|package| asked.contains(&format!("{package}/")));
            let (named, others): (Vec<_>, Vec<_>) = left.into_iter().partition(is_asked);
            if named.is_empty() {
                return found;
            }
            let uses = named.iter().flat_map(|text| text.lines());
            asked = uses
                .filter(|line| line.trim_start().starts_with("use "))
                .collect();
            found.extend(named);
            left = others;
        }
    }
}

/// The packages that `text` declares, without their versions.
fn packages(text: &str) -> impl Iterator<Item = &str> {
    let named = text.lines().filter_map(|line| {
        let name = line.trim_start().strip_prefix("package ")?;
        name.split(['@', ';', '{', ' ']).next()
    });
    named.filter(|name| name.contains(':'))
}

/// The texts of the WIT at `input`: a file, a folder that holds one package
/// or several, with those they use under `deps/`, or a component.
pub fn read(input: &Path) -> Result<Vec<String>, String> {
    if input.is_dir() {
        let mut texts = folder(input)?;
        let mut deps = below(&input.join("deps"));
        deps.retain(|path| path.is_dir() || is(path, "wit"));
        for path in deps {
            texts.extend(read(&path)?);
        }
        if texts.is_empty() {
            return Err(format!("no `.wit` files found in `{}`", input.display()));
        }
        return Ok(texts);
    }
    let failed = |e: std::io::Error| format!("could not read `{}`: {e}", input.display());
    if is(input, "wit") {
        return Ok(vec![fs::read_to_string(input).map_err(failed)?]);
    }
    if is(input, "wasm") {
        let bytes = fs::read(input).map_err(failed)?;
        let decoded = wit_component::decode(&bytes)
            .map_err(|e| format!("failed to decode component: {e}"))?;
        return printed(&decoded);
    }
    let extension = input.extension().unwrap_or_default().to_string_lossy();
    Err(format!(
        "unsupported input extension `.{extension}` (expected `.wit` or `.wasm`)"
    ))
}

/// The WIT of what `decoded` imports and exports.
pub fn printed(decoded: &wit_component::DecodedWasm) -> Result<Vec<String>, String> {
    let packages = decoded.resolve().packages.iter().map(|(id, _)| id);
    let packages: Vec<_> = packages.filter(|id| *id != decoded.package()).collect();
    let Some((first, others)) = packages.split_first() else {
        return Ok(Vec::new());
    };
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    let done = printer.print(decoded.resolve(), *first, others);
    done.map_err(|e| format!("could not print a component's WIT: {e:#}"))?;
    Ok(vec![printer.output.into()])
}

/// The files of `dir`: one that does not name its package is of the one that
/// another names.
fn folder(dir: &Path) -> Result<Vec<String>, String> {
    let mut texts = Vec::new();
    for path in below(dir).iter().filter(|path| is(path, "wit")) {
        let text = fs::read_to_string(path);
        texts.push(text.map_err(|e| format!("could not read `{}`: {e}", path.display()))?);
    }
    let lines = texts.iter().flat_map(|text| text.lines());
    let header = { lines }.find(|line| line.starts_with("package ") && line.contains(';'));
    let header = header.unwrap_or_default().to_string();
    for text in &mut texts {
        if packages(text).next().is_none() {
            text.insert_str(0, &format!("{header}\n"));
        }
    }
    Ok(texts)
}

/// What the folder `dir` holds, sorted.
fn below(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn is(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}
