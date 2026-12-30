//! `canon bindgen` — generate Canon source from a WIT package or a
//! WebAssembly Component: [`generate_from_path`] says what the files hold,
//! [`write`] puts them in a folder.

use std::fs;
use std::path::{Path, PathBuf};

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

/// The files that bind the WIT at `input` ([`crate::wit::read`]).
pub fn generate_from_path(input: &Path) -> Result<Vec<EmittedFile>, String> {
    let texts = crate::wit::read(input)?;
    // A case of the WIT that has one of these names needs a declaration.
    let names = prelude_names().filter(|name| is_prelude_name(name));
    let names: Vec<&str> = BUILTIN_TYPES.iter().copied().chain(names).collect();
    let names = format!(" {} ", names.join(" "));
    let written = kept(
        "bindings",
        sheets([&names[..]]) + &sheets(texts.iter().map(String::as_str)),
    );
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
