//! `textDocument/*` request and notification handlers, plus the hover
//! and go-to-definition machinery they depend on.
use crate::bindgen::camel_to_kebab;
use crate::error::Span;
use crate::loader::{in_sight, BUNDLED_PACKAGES};

use crate::syntax::printer::{header, item as written};
use crate::syntax::tree::{Item, Node, Type};

use std::path::{Path, PathBuf};

use super::completion::completion_items;
use super::state::LspServer;
use super::{
    json_escape, json_get_nested_string, json_get_position, send_message, send_response,
    uri_to_path, word_at_position,
};

impl LspServer {
    // -----------------------------------------------------------------------
    // textDocument/didOpen
    // -----------------------------------------------------------------------

    pub(super) fn handle_did_open(&mut self, msg: &str) {
        if let Some(uri) = json_get_nested_string(msg, "textDocument", "uri") {
            if !uri.ends_with(".can") {
                return;
            }
            if let Some(text) = json_get_nested_string(msg, "textDocument", "text") {
                self.files.insert(uri.clone(), text);
                self.publish_diagnostics(&uri);
            }
        }
    }

    // -----------------------------------------------------------------------
    // textDocument/didChange  (full sync — change kind 1)
    // -----------------------------------------------------------------------

    pub(super) fn handle_did_change(&mut self, msg: &str) {
        if let Some(uri) = json_get_nested_string(msg, "textDocument", "uri") {
            if !uri.ends_with(".can") {
                return;
            }
            // Full document text is in contentChanges[0].text
            if let Some(text) = super::extract_content_change_text(msg) {
                self.files.insert(uri.clone(), text);
                self.publish_diagnostics(&uri);
            }
        }
    }

    // -----------------------------------------------------------------------
    // textDocument/didSave
    // -----------------------------------------------------------------------

    pub(super) fn handle_did_save(&mut self, msg: &str) {
        if let Some(uri) = json_get_nested_string(msg, "textDocument", "uri") {
            if !uri.ends_with(".can") {
                return;
            }
            // If the save notification includes text, use it
            if let Some(text) = super::extract_param_text(msg) {
                self.files.insert(uri.clone(), text);
            } else {
                // Otherwise re-read from disk
                let path = uri_to_path(&uri);
                if let Ok(text) = std::fs::read_to_string(&path) {
                    self.files.insert(uri.clone(), text);
                }
            }
            self.publish_diagnostics(&uri);
        }
    }

    // -----------------------------------------------------------------------
    // textDocument/didClose
    // -----------------------------------------------------------------------

    pub(super) fn handle_did_close(&mut self, msg: &str) {
        if let Some(uri) = json_get_nested_string(msg, "textDocument", "uri") {
            self.files.remove(&uri);
            // Clear diagnostics for the closed file
            let notification = format!(
                r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{}","diagnostics":[]}}}}"#,
                json_escape(&uri)
            );
            send_message(&notification);
        }
    }

    // -----------------------------------------------------------------------
    // Hover, go to definition, completion
    // -----------------------------------------------------------------------

    /// Answers a request about a place in an open file with what `answer`
    /// says of its source, its path and the place, or with `null`.
    pub(super) fn answer_at(
        &self,
        msg: &str,
        id: Option<String>,
        answer: impl Fn(&str, &Path, (u32, u32)) -> Option<String>,
    ) {
        let Some(id) = id else { return };
        let uri = json_get_nested_string(msg, "textDocument", "uri");
        let said = uri.zip(json_get_position(msg)).and_then(|(uri, place)| {
            let source = self.files.get(&uri)?;
            answer(source, Path::new(&uri_to_path(&uri)), place)
        });
        send_response(&id, said.as_deref().unwrap_or("null"));
    }

    // -----------------------------------------------------------------------
    // Formatting
    // -----------------------------------------------------------------------

    pub(super) fn handle_formatting(&self, msg: &str, id: Option<String>) {
        let id = match id {
            Some(id) => id,
            None => return,
        };

        let uri = match json_get_nested_string(msg, "textDocument", "uri") {
            Some(u) => u,
            None => {
                send_response(&id, "null");
                return;
            }
        };

        let source = match self.files.get(&uri) {
            Some(s) => s.as_str(),
            None => {
                send_response(&id, "null");
                return;
            }
        };

        let formatted = match crate::syntax::format(source) {
            Ok(f) => f,
            Err(_) => {
                // If the source can't be parsed, return no edits.
                send_response(&id, "[]");
                return;
            }
        };

        if formatted == source {
            // Already formatted — return empty edit list.
            send_response(&id, "[]");
            return;
        }

        // Return a single TextEdit that replaces the entire document.
        let line_count = source.lines().count() + 1;
        let last_line_len = source.lines().last().map_or(0, |l| l.len());
        let result = format!(
            r#"[{{"range":{{"start":{{"line":0,"character":0}},"end":{{"line":{},"character":{}}}}},"newText":"{}"}}]"#,
            line_count,
            last_line_len,
            json_escape(&formatted)
        );
        send_response(&id, &result);
    }
}

// ===========================================================================
// Hover
// ===========================================================================

/// The types the compiler holds, which no source defines.
pub(super) const BUILTINS: [(&str, &str); 7] = [
    ("Byte", "a number from 0 to 255"),
    ("Float", "a number with a decimal part, on 64 bits"),
    ("Int", "a whole number, on 64 bits"),
    ("List", "values of one type, in order: `List(T)`"),
    ("Never", "what a passage that does not come back answers"),
    (
        "Nothing",
        "what holds nothing: `X | Nothing` may be missing",
    ),
    ("Text", "a text, in UTF-8"),
];

/// What the declarations in sight say of the name at `place`.
pub(super) fn hover(source: &str, path: &Path, place: (u32, u32)) -> Option<String> {
    let word = word_at_position(source, place.0, place.1)?;
    let value = told(&in_sight(path, source), &word)?;
    Some(format!(
        r#"{{"contents":{{"kind":"markdown","value":"{}"}}}}"#,
        json_escape(&value)
    ))
}

/// `name` as it is defined, or the types it is a case of, and the headers
/// of the passages that give it.
fn told(sight: &[(PathBuf, Item)], name: &str) -> Option<String> {
    let types = || {
        sight.iter().filter_map(|(_, item)| match item {
            Item::Type(t) => Some(t),
            _ => None,
        })
    };
    let is_case = |t: &&Type| t.cases().any(|case| case.head() == Some(name));
    let builtin = BUILTINS.iter().find(|(n, _)| *n == name);
    let mut lines: Vec<String> = { types().filter(|t| t.name == name) }
        .map(defined)
        .collect();
    if lines.is_empty() && builtin.is_none() {
        lines.extend(types().filter(is_case).map(defined));
    }
    lines.extend(sight.iter().filter_map(|(_, item)| match item {
        Item::Passage(p) if p.answered().any(|n| n == name) => Some(header(p)),
        _ => None,
    }));
    let says = builtin.map(|(name, says)| format!("`{name}`: {says}."));
    let code = (!lines.is_empty()).then(|| format!("```canon\n{}\n```", lines.join("\n")));
    let said: Vec<String> = says.into_iter().chain(code).collect();
    (!said.is_empty()).then(|| said.join("\n\n"))
}

pub(super) fn defined(t: &Type) -> String {
    written(&Item::Type(t.clone()))
}

// ===========================================================================
// Completion
// ===========================================================================

pub(super) fn completion(source: &str, path: &Path, (line, character): (u32, u32)) -> String {
    let mut lines = source.split_inclusive('\n');
    let above: usize = lines.by_ref().take(line as usize).map(str::len).sum();
    let line = lines.next().unwrap_or("");
    let in_line: usize = { line.chars().take(character as usize) }
        .map(char::len_utf8)
        .sum();
    let sight = || in_sight(path, source).into_iter().map(|(_, item)| item);
    let items = completion_items(&source[..above + in_line], || sight().collect());
    // An editor sorts by `sortText`, so the order found here is kept.
    let items = items.iter().enumerate().map(|(n, item)| {
        format!(
            r#"{{"label":"{}","kind":{},"detail":"{}","sortText":"{n:05}"}}"#,
            json_escape(&item.label),
            item.kind,
            json_escape(&item.detail)
        )
    });
    let items = items.collect::<Vec<_>>().join(",");
    format!(r#"{{"isIncomplete":false,"items":[{items}]}}"#)
}

// ===========================================================================
// Go to Definition
// ===========================================================================

/// Where the name at `place` is declared. In a generated binding, that is
/// the WIT it comes from.
pub(super) fn definition(source: &str, path: &Path, place: (u32, u32)) -> Option<String> {
    let word = word_at_position(source, place.0, place.1)?;
    let of_wit = resolve_to_wit_declaration(&path.to_string_lossy(), &word);
    let of_wit = of_wit.map(|(path, line, column)| (path, Span::new(0, 0, line, column)));
    let (path, span) = of_wit.or_else(|| declared(&in_sight(path, source), &word))?;
    // An installed compiler's own sources are nowhere on the disk.
    path.exists().then(|| {
        let line = span.line.saturating_sub(1);
        let from = span.column.saturating_sub(1);
        format!(
            r#"{{"uri":"{}","range":{{"start":{{"line":{line},"character":{from}}},"end":{{"line":{line},"character":{}}}}}}}"#,
            json_escape(&path_to_uri(&path.to_string_lossy())),
            from as usize + word.len()
        )
    })
}

/// Where `name` is defined, or else named as a case, or as the answer of a
/// passage.
fn declared(sight: &[(PathBuf, Item)], name: &str) -> Option<(PathBuf, Span)> {
    let first = |place: &dyn Fn(&Item) -> Option<Span>| {
        { sight.iter() }.find_map(|(path, item)| Some((path.clone(), place(item)?)))
    };
    let named = |nodes: &mut dyn Iterator<Item = &Node>| {
        let mut nodes = nodes.filter(|n| n.head() == Some(name));
        nodes.next().map(|n| n.span)
    };
    let defined = first(&|item| match item {
        Item::Type(t) if t.name == name => Some(t.span),
        _ => None,
    });
    let case = || {
        first(&|item| match item {
            Item::Type(t) => named(&mut t.cases()),
            _ => None,
        })
    };
    let answer = || {
        first(&|item| match item {
            Item::Passage(p) if p.gives() == Some(name) => Some(p.answers[0].span),
            Item::Passage(p) => named(&mut p.answers.iter()),
            _ => None,
        })
    };
    defined.or_else(case).or_else(answer)
}

/// Convert a filesystem path to a `file://` URI.
fn path_to_uri(path: &str) -> String {
    if path.starts_with('/') {
        format!("file://{}", path)
    } else {
        format!("file:///{}", path)
    }
}

// -----------------------------------------------------------------------
// Slice 5: go-to-definition from a bindgen file → WIT source.
//
// `canon install` writes bindgen output with bare `extern Wasm`
// markers; the canonical-ABI URN lives in `<bindgen>/_install.toml`.
// The WIT file itself — the actual source-of-truth definition the
// bindgen was generated from — is reachable through the project's
// `wit/` directory.
//
// The flow when the LSP gets a textDocument/definition request on a
// bindgen file:
//
//   1. `urn_for_bindgen_file(current_file)` — is this file a bindgen
//      artifact? Returns the file's interface URN if so.
//   2. `wit_file_for_urn(urn, current_file)` — scan the project's
//      `wit/` sources to find the matching `.wit` file on disk.
//   3. `find_wit_decl(wit_path, kebab_name)` — scan the WIT for a
//      declaration matching the (camelCase → kebab) version of the
//      identifier the user clicked.
//
// Returns `(wit_file_path, line, column)` (1-indexed). All failures
// return `None` so the LSP can fall back to the ordinary in-file /
// follow-imports resolution.
// -----------------------------------------------------------------------

/// Top-level entry point for the slice-5 navigation. Combines the three
/// helpers below. Returns the target file path plus a 1-indexed line and
/// column inside it.
fn resolve_to_wit_declaration(current_file: &str, word: &str) -> Option<(PathBuf, u32, u32)> {
    let urn = urn_for_bindgen_file(current_file)?;
    let (wit_path, _iface) = wit_file_for_urn(&urn, current_file)?;
    let kebab = camel_to_kebab(word);
    let (line, col) = find_wit_decl(&wit_path, &kebab)?;
    Some((wit_path, line, col))
}

/// Determine the WIT interface URN that backs the given source file,
/// if it's a binding file. The URN is derived from the file's vendored
/// path (`<ns>/<name>@<version>/<iface>/main.can` — see docs/src/spec/modules.md), for
/// both bundled package files and files under a project's `bindgen/`
/// or its dependencies.
fn urn_for_bindgen_file(current_file: &str) -> Option<String> {
    // Bundled-package lookup.
    for pkg in BUNDLED_PACKAGES {
        for file in pkg.files {
            if file.abs_path == current_file {
                return crate::loader::urn_base_for_bundled_path(file.path);
            }
        }
    }

    // Project vendored-tree lookup.
    let path = PathBuf::from(current_file);
    let project_root = find_project_root_from(&path)?;
    let deps_dir = crate::deps::dir(&project_root).ok().flatten();
    for root in std::iter::once(project_root.join("bindgen")).chain(deps_dir) {
        if let Ok(rel) = path.strip_prefix(root) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            return crate::loader::urn_base_for_bundled_path(&rel_str);
        }
    }
    None
}

/// Locate the `.wit` file backing a given URN. The lookup scans the
/// project's `wit/` directory — the file-structure declaration of
/// external imports: each immediate entry is either a directory of
/// `.wit` files (look for `<pkg>.wit` inside) or a single `.wit` file
/// (match it by the `package <ns>:<pkg>` header it declares).
///
/// For bundled bindgen files (the compiler's own `canon`), the
/// project root we walk up to is `packages/canon/`, whose
/// `wit/wasi/` directory holds the vendored WASI WIT files.
fn wit_file_for_urn(urn: &str, current_file: &str) -> Option<(PathBuf, String)> {
    // Parse `<ns>:<pkg>/<iface>@<ver>` (or without `@<ver>`).
    let head = urn.rsplit_once('@').map(|(h, _)| h).unwrap_or(urn);
    let (ns_pkg, iface) = head.rsplit_once('/')?;
    let (ns, pkg) = ns_pkg.split_once(':')?;

    let project_root = find_project_root_from(&PathBuf::from(current_file))?;
    let wit_root = project_root.join("wit");
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&wit_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();

    for entry in entries {
        if entry.is_dir() {
            let candidate = entry.join(format!("{}.wit", pkg));
            if candidate.is_file() {
                return Some((candidate, iface.to_string()));
            }
        } else if entry.extension().and_then(|s| s.to_str()) == Some("wit")
            && std::fs::read_to_string(&entry).is_ok_and(|src| wit_declares_package(&src, ns, pkg))
        {
            return Some((entry, iface.to_string()));
        }
    }
    None
}

/// True when a WIT source's `package` declaration names `<ns>:<pkg>`
/// (with or without a trailing `@<version>`).
fn wit_declares_package(src: &str, ns: &str, pkg: &str) -> bool {
    let want = format!("{ns}:{pkg}");
    src.lines().any(|line| {
        let Some(rest) = line.trim().strip_prefix("package ") else {
            return false;
        };
        let Some(tail) = rest.trim().strip_prefix(want.as_str()) else {
            return false;
        };
        matches!(
            tail.chars().next(),
            None | Some('@') | Some(';') | Some(' ')
        )
    })
}

/// Scan a `.wit` file for a kebab-case identifier appearing in a
/// declaration position. Returns 1-indexed `(line, column)` of the
/// declaration's name token, or `None` if no match.
///
/// We don't reach for a full WIT parser — the LSP only needs to land
/// the cursor near the right symbol, and the WIT syntax is regular
/// enough that a small line-by-line scan does the job. Recognised
/// declaration shapes:
///
///   * `<name>: func(…)` — free-standing function
///   * `type <name> = …` — type alias
///   * `record <name> { … }` — record / product
///   * `variant <name> { … }` — variant / sum
///   * `enum <name> { … }` — enum
///   * `flags <name> { … }` — bitflags
///   * `resource <name>` — resource type
///   * `interface <name>` — interface itself (matched when the user
///     navigates from the bindgen file by clicking on a name that
///     happens to equal the interface's snake-cased filename)
fn find_wit_decl(wit_path: &Path, kebab_name: &str) -> Option<(u32, u32)> {
    let src = std::fs::read_to_string(wit_path).ok()?;
    for (idx, line) in src.lines().enumerate() {
        let line_no = idx as u32 + 1;
        let leading_ws = line.len() - line.trim_start().len();
        let trimmed = line.trim_start();

        // Function: `<name>: func(…)` or `<name>: async func(…)`.
        if let Some(rest) = trimmed.strip_prefix(kebab_name) {
            if let Some(after_colon) = rest.strip_prefix(':') {
                let after = after_colon.trim_start();
                if after.starts_with("func") || after.starts_with("async") {
                    return Some((line_no, (leading_ws + 1) as u32));
                }
            }
        }

        // Keyword-led declarations: `type foo`, `record foo`, etc.
        for kw in [
            "type",
            "record",
            "variant",
            "enum",
            "flags",
            "resource",
            "interface",
        ] {
            let prefix = format!("{} {}", kw, kebab_name);
            if trimmed.starts_with(&prefix) {
                // Check that the kebab name ends cleanly (next char is
                // space, `{`, `=`, `(`, `<`, or end-of-line) so we don't
                // match prefixes like `foo` against `foo-bar`.
                let after = &trimmed[prefix.len()..];
                if after
                    .chars()
                    .next()
                    .map(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                    .unwrap_or(true)
                {
                    return Some((line_no, (leading_ws + kw.len() + 2) as u32));
                }
            }
        }
    }
    None
}

/// Walk up from `start` looking for the nearest project root — a
/// directory carrying one of the structural markers (`src/main.can`,
/// `wit/`, `bindgen/`). See `install::is_project_root`.
fn find_project_root_from(start: &Path) -> Option<PathBuf> {
    crate::install::find_project_root(start)
}

#[cfg(test)]
mod tests {
    //! Tests for the slice-5 WIT-navigation helpers. These exercise the
    //! filesystem-level lookups end-to-end against the stdlib's own
    //! `packages/canon/wit/wasi/` fixtures; the higher-level LSP
    //! request/response plumbing is still tested by hand against editors.
    use super::*;
    use std::fs;

    /// Build a fresh tmpdir under `target/lsp-test-tmp/<name>`. Matches
    /// the pattern used in `tests/install_test.rs`; we duplicate the
    /// helper rather than share to keep this module's deps minimal.
    fn tmpdir(name: &str) -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.push("target");
        p.push("lsp-test-tmp");
        p.push(name);
        if p.exists() {
            fs::remove_dir_all(&p).expect("clean tmpdir");
        }
        fs::create_dir_all(&p).expect("create tmpdir");
        p
    }

    #[test]
    fn find_wit_decl_locates_function() {
        // `wit/wasi/clocks.wit` declares `now: func() -> ...`
        // inside the `monotonic-clock` interface. Find it.
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi/clocks.wit");
        let (line, col) = find_wit_decl(&path, "now").expect("should find `now`");
        assert!(line > 0);
        assert!(col > 0);

        // Read back that exact line and verify it's the function decl.
        let src = fs::read_to_string(&path).unwrap();
        let actual_line = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual_line.contains("now:") && actual_line.contains("func"),
            "line {line} should be `now: func…`, got `{actual_line}`",
        );
    }

    #[test]
    fn find_wit_decl_locates_kebab_function() {
        // `get-resolution: func()` is the kebab form `getResolution`
        // becomes in the bindgen. Verify the kebab scan finds it.
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi/clocks.wit");
        let (line, _) =
            find_wit_decl(&path, "get-resolution").expect("should find `get-resolution`");
        let src = fs::read_to_string(&path).unwrap();
        let actual_line = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual_line.contains("get-resolution:") && actual_line.contains("func"),
            "line {line} should be `get-resolution: func…`, got `{actual_line}`",
        );
    }

    #[test]
    fn find_wit_decl_locates_type_alias() {
        // `type duration = u64` inside `wasi:clocks/types`.
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi/clocks.wit");
        let (line, _) = find_wit_decl(&path, "duration").expect("should find `duration`");
        let src = fs::read_to_string(&path).unwrap();
        let actual_line = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual_line.contains("type duration"),
            "line {line} should be `type duration…`, got `{actual_line}`",
        );
    }

    #[test]
    fn find_wit_decl_locates_interface() {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi/clocks.wit");
        let (line, _) =
            find_wit_decl(&path, "monotonic-clock").expect("should find `monotonic-clock`");
        let src = fs::read_to_string(&path).unwrap();
        let actual_line = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual_line.contains("interface monotonic-clock"),
            "line {line} should be `interface monotonic-clock…`, got `{actual_line}`",
        );
    }

    #[test]
    fn find_wit_decl_does_not_match_prefixes() {
        // `now` is a real function in clocks.wit; `no` is not, but we
        // need to make sure we don't half-match `now:` against the
        // kebab name `no`.
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi/clocks.wit");
        let result = find_wit_decl(&path, "no");
        assert!(
            result.is_none(),
            "`no` is not a declaration in clocks.wit; got {result:?}",
        );
    }

    #[test]
    fn end_to_end_resolves_function_in_bindgen_file_to_wit() {
        // Full slice-5 contract:
        //   1. tmp project with a WIT source under `wit/`
        //   2. run install — produces `bindgen/wasi/.../monotonic-clock/main.can` + index
        //   3. resolve_to_wit_declaration(<that file>, "Now")
        //      should land us on the `now: func…` line in the WIT
        let root = tmpdir("e2e_resolve");
        let wit_dir = root.join("wit");
        fs::create_dir_all(&wit_dir).unwrap();
        let wit_src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/wit/monotonic-clock.wit");
        fs::copy(&wit_src, wit_dir.join("monotonic-clock.wit")).unwrap();
        crate::install::install(&root).expect("install");

        let bindgen_file = root.join("bindgen/wasi/clocks@0.3.3/monotonic-clock/main.can");
        assert!(bindgen_file.is_file());
        let bindgen_str = bindgen_file.to_string_lossy().to_string();

        let (wit_path, line, col) =
            resolve_to_wit_declaration(&bindgen_str, "Now").expect("should resolve");
        assert_eq!(wit_path, wit_dir.join("monotonic-clock.wit"));

        let src = fs::read_to_string(&wit_path).unwrap();
        let actual_line = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual_line.contains("now:") && actual_line.contains("func"),
            "resolved line {line} (col {col}) should be `now: func…`, got `{actual_line}`",
        );
    }

    #[test]
    fn end_to_end_resolves_a_name_back_to_kebab() {
        // `GetResolution`, as it appears in the bindgen, must
        // be reverse-mapped to `get-resolution` for the WIT scan.
        let root = tmpdir("e2e_camel");
        let wit_dir = root.join("wit");
        fs::create_dir_all(&wit_dir).unwrap();
        let wit_src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/wit/monotonic-clock.wit");
        fs::copy(&wit_src, wit_dir.join("monotonic-clock.wit")).unwrap();
        crate::install::install(&root).expect("install");

        let bindgen_file = root.join("bindgen/wasi/clocks@0.3.3/monotonic-clock/main.can");
        let (_, line, _) =
            resolve_to_wit_declaration(&bindgen_file.to_string_lossy(), "GetResolution")
                .expect("the name should resolve via kebab conversion");

        let src = fs::read_to_string(wit_dir.join("monotonic-clock.wit")).unwrap();
        let actual = src.lines().nth((line - 1) as usize).unwrap();
        assert!(
            actual.contains("get-resolution"),
            "line {line} should be `get-resolution…`, got `{actual}`",
        );
    }

    #[test]
    fn returns_none_for_non_bindgen_file() {
        // A regular `.can` file (not under any `bindgen/` directory) should
        // resolve to nothing — the LSP will then fall back to its
        // ordinary in-file / follow-imports lookup.
        let root = tmpdir("non_bindgen");
        let src_dir = root.join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let main = src_dir.join("main.can");
        fs::write(&main, "Run -> 0\n  0 = 0\n").unwrap();

        let result = resolve_to_wit_declaration(&main.to_string_lossy(), "Run");
        assert!(
            result.is_none(),
            "non-bindgen file should yield no WIT location; got {result:?}",
        );
    }
}
