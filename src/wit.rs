//! The WIT files that bindings name, for `canonc` to read
//! (`canonc/src/interfaces/`).

use std::fs;
use std::path::{Path, PathBuf};

/// The vendored WASI: what a binding names where its project has no WIT of its own.
pub const WASI: [&str; 6] = [
    include_str!("../packages/canon/wit/wasi/cli.wit"),
    include_str!("../packages/canon/wit/wasi/clocks.wit"),
    include_str!("../packages/canon/wit/wasi/filesystem.wit"),
    include_str!("../packages/canon/wit/wasi/http.wit"),
    include_str!("../packages/canon/wit/wasi/random.wit"),
    include_str!("../packages/canon/wit/wasi/sockets.wit"),
];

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
        return Ok(vec![sealed(&bytes)]);
    }
    let extension = input.extension().unwrap_or_default().to_string_lossy();
    Err(format!(
        "unsupported input extension `.{extension}` (expected `.wit` or `.wasm`)"
    ))
}

/// The hex of `component` but for its modules and its custom sections, which
/// say nothing of its types: `canonc` reads them in it as it does in a WIT.
pub fn sealed(component: &[u8]) -> String {
    let (preamble, mut rest) = component.split_at(component.len().min(8));
    let mut kept = preamble.to_vec();
    while let Some(length) = whole(rest) {
        let (section, others) = rest.split_at(length);
        if section[0] > 1 {
            kept.extend(section);
        }
        rest = others;
    }
    kept.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How many bytes the section that `bytes` start with takes, if it is whole.
fn whole(bytes: &[u8]) -> Option<usize> {
    let size = bytes.iter().skip(1).position(|byte| *byte < 128)? + 1;
    let digits = bytes[1..=size].iter().rev();
    let length = digits.fold(0, |length, byte| length << 7 | (*byte & 127) as usize);
    Some(size + 1 + length).filter(|end| *end <= bytes.len())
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
