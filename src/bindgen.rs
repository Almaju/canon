//! `canon bindgen` — generate Canon source from a WIT package or a
//! WebAssembly Component.
//!
//! Entry points:
//!
//!   - [`generate_from_path`] — high-level: takes a `.wit` file or directory,
//!     or a `.wasm` Component, parses it, and returns the set of files to
//!     write.
//!   - [`run`] — CLI glue: parses args, writes files to disk, prints what
//!     was emitted. Used by `main.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use wit_parser::{Resolve, UnresolvedPackageGroup};

use crate::checker::BUILTIN_TYPES;
use crate::codegen::canonc::said;
use crate::loader::{is_prelude_name, prelude_names};
use crate::reading::{sheets, unbound};

/// One file's worth of generated output, as `canonc/src/bindings/` writes it.
pub struct EmittedFile {
    pub relative_path: String,
    pub content: String,
    /// The WIT interface it was generated from,
    /// `"<ns>:<pkg>/<iface>@<version>"`, for the index of `canon install`.
    pub urn: String,
    /// The items that no source can say, and why: the caller tells them on
    /// stderr, since the language has no comments.
    pub skipped: Vec<String>,
}

/// Top-level error type for the bindgen pipeline. Stays a plain `String`
/// for now — there's no callers that need structured matching yet, and
/// the existing `CanonError` is span-bound which doesn't apply here.
#[derive(Debug)]
pub struct BindgenError(pub String);

impl std::fmt::Display for BindgenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BindgenError {}

impl From<String> for BindgenError {
    fn from(s: String) -> Self {
        BindgenError(s)
    }
}

impl From<&str> for BindgenError {
    fn from(s: &str) -> Self {
        BindgenError(s.to_string())
    }
}

/// Parse the given path and produce a list of files to write.
///
/// The path is dispatched by extension:
///
///   - `.wit`  — parsed as a single-file WIT package via `wit_parser`.
///   - `.wasm` — decoded as a Component; the embedded `component-type`
///     custom section is parsed via `wit_component::decode`.
///   - directory — pushed as a multi-file WIT package.
pub fn generate_from_path(input: &Path) -> Result<Vec<EmittedFile>, BindgenError> {
    let resolve = parse_input(input)?;
    let mut packages = resolve.packages.iter().map(|(id, _)| id);
    let Some(first) = packages.next() else {
        return Ok(Vec::new());
    };
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    printer
        .print(&resolve, first, &packages.collect::<Vec<_>>())
        .map_err(|e| BindgenError(format!("could not print `{}`: {e}", input.display())))?;
    // A case of the WIT that has one of these names needs a declaration.
    let names = prelude_names().filter(|name| is_prelude_name(name));
    let names: Vec<&str> = BUILTIN_TYPES.iter().copied().chain(names).collect();
    let names = format!(" {} ", names.join(" "));
    let wit = printer.output.to_string();
    let written = said("bindings", sheets([&names[..], &wit]));
    let written = written.ok_or("the generator stopped on this WIT")?;
    if let Some(message) = written.strip_prefix('!') {
        return Err(BindgenError(message.to_string()));
    }
    let files = unbound(&written);
    let files = files.as_chunks::<4>().0.iter();
    let files = files.map(|[path, urn, skipped, content]| EmittedFile {
        relative_path: path.to_string(),
        content: content.to_string(),
        urn: urn.to_string(),
        skipped: skipped.lines().map(str::to_string).collect(),
    });
    Ok(files.collect())
}

pub(crate) fn parse_input(input: &Path) -> Result<Resolve, BindgenError> {
    if input.is_dir() {
        return parse_wit_directory(input);
    }

    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "wit" => {
            let mut resolve = Resolve::default();
            resolve
                .push_file(input)
                .map_err(|e| BindgenError(format!("failed to parse `{}`: {e}", input.display())))?;
            Ok(resolve)
        }
        "wasm" => {
            let bytes = fs::read(input)
                .map_err(|e| BindgenError(format!("could not read `{}`: {e}", input.display())))?;
            let decoded = wit_component::decode(&bytes)
                .map_err(|e| BindgenError(format!("failed to decode component: {e}")))?;
            // Both `Component` and `WitPackage` variants carry a `Resolve`
            // we can walk; we don't need to distinguish them for emission.
            match decoded {
                wit_component::DecodedWasm::Component(resolve, _) => Ok(resolve),
                wit_component::DecodedWasm::WitPackage(resolve, _) => Ok(resolve),
            }
        }
        other => Err(BindgenError(format!(
            "unsupported input extension `.{}` (expected `.wit` or `.wasm`)",
            other
        ))),
    }
}

/// Load a WIT directory into a single `Resolve`.
///
/// `Resolve::push_dir` takes the single-package layout with a nested
/// `deps/` directory; failing that, the directory is flat. The stdlib's vendored
/// `wit/wasi/` is a flat
/// collection of independent packages (`cli.wit`, `clocks.wit`, …) that
/// cross-reference each other through `import wasi:<pkg>/<iface>`
/// declarations in their world definitions.
///
/// `UnresolvedPackageGroup::parse_dir` parses every `*.wit` file in the
/// directory into a single unresolved group without touching the
/// `Resolve`, and `push_group` then resolves them as a batch (with
/// topological sort + cycle detection). That gives us a one-shot load
/// with no partial-state retries.
fn parse_wit_directory(dir: &Path) -> Result<Resolve, BindgenError> {
    // A directory is one package (its files share a `package` header,
    // with `deps/` beside them) — the WIT convention — or a flat set of
    // packages, a file each, like the vendored WASI.
    let mut single = Resolve::default();
    if single.push_dir(dir).is_ok() {
        return Ok(single);
    }
    // Collect every `.wit` file under the directory into its own
    // `UnresolvedPackageGroup`. `parse_dir` would fail here because it
    // assumes the directory holds one package; we hold many (cli, clocks,
    // …) in a flat layout.
    let mut wit_files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| BindgenError(format!("could not read `{}`: {e}", dir.display())))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("wit"))
        .collect();
    if wit_files.is_empty() {
        return Err(BindgenError(format!(
            "no `.wit` files found in `{}`",
            dir.display()
        )));
    }
    wit_files.sort();

    let mut groups = Vec::with_capacity(wit_files.len());
    for path in &wit_files {
        let contents = fs::read_to_string(path)
            .map_err(|e| BindgenError(format!("could not read `{}`: {e}", path.display())))?;
        let group = UnresolvedPackageGroup::parse(path, &contents)
            .map_err(|(_, e)| BindgenError(format!("failed to parse `{}`: {e}", path.display())))?;
        groups.push(group);
    }

    // `push_groups` topologically sorts internally, so the choice of which
    // group plays the "main" role is purely formal — every package gets
    // loaded either way. We arbitrarily promote the last one (alphabetical
    // sort puts `sockets.wit` last for WASI, but the order doesn't matter).
    // Stable items only: an `@unstable` one is no host's to provide.
    let mut resolve = Resolve::default();
    let main = groups
        .pop()
        .expect("non-empty after the wit_files.is_empty() check");
    resolve.push_groups(main, groups).map_err(|e| {
        BindgenError(format!(
            "failed to resolve WIT directory `{}`: {e}",
            dir.display()
        ))
    })?;
    Ok(resolve)
}

/// Outcome of a successful `canon bindgen` invocation.
pub struct RunOutcome {
    /// Paths that were written.
    pub written: Vec<PathBuf>,
    /// Items the generator skipped because their shape isn't yet
    /// representable in Canon. Surfaced to stderr by the CLI.
    pub skipped: Vec<String>,
}

/// CLI entry point. Reads `<input>` and writes files to `<out_dir>` (or
/// the current directory if `out_dir` is `None`).
pub fn run(input: &Path, out_dir: Option<&Path>) -> Result<RunOutcome, BindgenError> {
    let emitted = generate_from_path(input)?;
    let base: PathBuf = out_dir
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    let mut written = Vec::new();
    let mut skipped = Vec::new();
    for file in emitted {
        // An interface whose every item was skipped is no file.
        if file.content.is_empty() {
            skipped.extend(file.skipped);
            continue;
        }
        let path = base.join(&file.relative_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                BindgenError(format!("could not create `{}`: {e}", parent.display()))
            })?;
        }
        fs::write(&path, file.content)
            .map_err(|e| BindgenError(format!("could not write `{}`: {e}", path.display())))?;
        written.push(path);
        skipped.extend(file.skipped);
    }
    Ok(RunOutcome { written, skipped })
}
