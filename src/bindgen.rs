//! `canon bindgen` — generate Canon source from a WIT package or a
//! WebAssembly Component: [`generate_from_path`] says what the files hold,
//! [`write`] puts them in a folder.

use std::fs;
use std::path::{Path, PathBuf};

use wit_parser::{Resolve, UnresolvedPackageGroup};

use crate::checker::BUILTIN_TYPES;
use crate::codegen::canonc::kept;
use crate::loader::{is_prelude_name, prelude_names};
use crate::reading::{sheets, unbound};

/// One file's worth of generated output, as `canonc/src/bindings/` writes it.
pub struct EmittedFile {
    pub relative_path: String,
    pub content: String,
    /// The items that no source can say, and why: the caller tells them on
    /// stderr, since the language has no comments.
    pub skipped: Vec<String>,
}

/// Parse the given path and produce a list of files to write.
///
/// The path is dispatched by extension:
///
///   - `.wit`  — parsed as a single-file WIT package via `wit_parser`.
///   - `.wasm` — decoded as a Component; the embedded `component-type`
///     custom section is parsed via `wit_component::decode`.
///   - directory — pushed as a multi-file WIT package.
pub fn generate_from_path(input: &Path) -> Result<Vec<EmittedFile>, String> {
    let resolve = parse_input(input)?;
    let mut packages = resolve.packages.iter().map(|(id, _)| id);
    let Some(first) = packages.next() else {
        return Ok(Vec::new());
    };
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    printer
        .print(&resolve, first, &packages.collect::<Vec<_>>())
        .map_err(|e| format!("could not print `{}`: {e}", input.display()))?;
    // A case of the WIT that has one of these names needs a declaration.
    let names = prelude_names().filter(|name| is_prelude_name(name));
    let names: Vec<&str> = BUILTIN_TYPES.iter().copied().chain(names).collect();
    let names = format!(" {} ", names.join(" "));
    let wit = printer.output.to_string();
    let written = kept("bindings", sheets([&names[..], &wit]));
    let written = written.ok_or("the generator stopped on this WIT")?;
    if let Some(message) = written.strip_prefix('!') {
        return Err(message.to_string());
    }
    let files = unbound(&written);
    let files = files.as_chunks::<3>().0.iter();
    let files = files.map(|[path, skipped, content]| EmittedFile {
        relative_path: path.to_string(),
        content: content.to_string(),
        skipped: skipped.lines().map(str::to_string).collect(),
    });
    Ok(files.collect())
}

pub(crate) fn parse_input(input: &Path) -> Result<Resolve, String> {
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
                .map_err(|e| format!("failed to parse `{}`: {e}", input.display()))?;
            Ok(resolve)
        }
        "wasm" => {
            let bytes = fs::read(input)
                .map_err(|e| format!("could not read `{}`: {e}", input.display()))?;
            let decoded = wit_component::decode(&bytes)
                .map_err(|e| format!("failed to decode component: {e}"))?;
            // Both `Component` and `WitPackage` variants carry a `Resolve`
            // we can walk; we don't need to distinguish them for emission.
            match decoded {
                wit_component::DecodedWasm::Component(resolve, _) => Ok(resolve),
                wit_component::DecodedWasm::WitPackage(resolve, _) => Ok(resolve),
            }
        }
        other => Err(format!(
            "unsupported input extension `.{}` (expected `.wit` or `.wasm`)",
            other
        )),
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
fn parse_wit_directory(dir: &Path) -> Result<Resolve, String> {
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
        .map_err(|e| format!("could not read `{}`: {e}", dir.display()))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("wit"))
        .collect();
    if wit_files.is_empty() {
        return Err(format!("no `.wit` files found in `{}`", dir.display()));
    }
    wit_files.sort();

    let mut groups = Vec::with_capacity(wit_files.len());
    for path in &wit_files {
        let contents = fs::read_to_string(path)
            .map_err(|e| format!("could not read `{}`: {e}", path.display()))?;
        let group = UnresolvedPackageGroup::parse(path, &contents)
            .map_err(|(_, e)| format!("failed to parse `{}`: {e}", path.display()))?;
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
    resolve
        .push_groups(main, groups)
        .map_err(|e| format!("failed to resolve WIT directory `{}`: {e}", dir.display()))?;
    Ok(resolve)
}

/// What became of the bindings of a WIT.
#[derive(Debug, Default)]
pub struct Written {
    /// The path of each file they are in.
    pub files: Vec<PathBuf>,
    /// The items the generator skipped because their shape isn't yet
    /// representable in Canon. Surfaced to stderr by the CLI.
    pub skipped: Vec<String>,
    /// How many of the files were not there yet, or held something else.
    pub changed: usize,
}

/// Writes the bindings of the WIT at `input` in the folder `base`, those that
/// are not there yet.
pub fn write(input: &Path, base: &Path) -> Result<Written, String> {
    let mut written = Written::default();
    for file in generate_from_path(input)? {
        written.skipped.extend(file.skipped);
        // An interface whose every item was skipped is no file.
        if file.content.is_empty() {
            continue;
        }
        let path = base.join(&file.relative_path);
        if fs::read_to_string(&path).ok().as_ref() != Some(&file.content) {
            let folder = path.parent().unwrap_or(base);
            fs::create_dir_all(folder)
                .map_err(|e| format!("could not create `{}`: {e}", folder.display()))?;
            fs::write(&path, file.content)
                .map_err(|e| format!("could not write `{}`: {e}", path.display()))?;
            written.changed += 1;
        }
        written.files.push(path);
    }
    Ok(written)
}
