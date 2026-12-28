//! Server state and diagnostics.
//!
//! Holds the open-document map and the diagnostics path — the compiler
//! integration that turns buffer text into `publishDiagnostics`
//! notifications.
use crate::checker;
use crate::error::CanonError;
use crate::loader::{file_id_of, is_bundled, is_packaged, load_open};
use crate::written::{declarations, format, format_error};

use std::collections::HashMap;
use std::path::Path;

use super::{json_escape, send_message, uri_to_path};

pub(super) struct LspServer {
    /// Open file contents keyed by URI.
    pub(super) files: HashMap<String, String>,
    pub(super) initialized: bool,
}

impl LspServer {
    pub(super) fn new() -> Self {
        Self {
            files: HashMap::new(),
            initialized: false,
        }
    }

    // -----------------------------------------------------------------------
    // Diagnostics
    // -----------------------------------------------------------------------

    pub(super) fn publish_diagnostics(&self, uri: &str) {
        let source = match self.files.get(uri) {
            Some(s) => s.as_str(),
            None => return,
        };
        let file_path = uri_to_path(uri);
        let errors = check_source(source, &file_path);
        let mut diags = String::from("[");
        for (i, err) in errors.iter().enumerate() {
            if i > 0 {
                diags.push(',');
            }
            let span = err.span();
            // LSP uses 0-based lines/columns; Canon uses 1-based.
            let line = if span.line > 0 { span.line - 1 } else { 0 };
            let col = if span.column > 0 { span.column - 1 } else { 0 };
            let end_col = col + (span.end.saturating_sub(span.start) as u32).max(1);
            diags.push_str(&format!(
                r#"{{"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}},"severity":1,"source":"canon","message":"{}"}}"#,
                line, col, line, end_col,
                json_escape(err.message())
            ));
        }
        diags.push(']');

        let notification = format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{}","diagnostics":{}}}}}"#,
            json_escape(uri),
            diags
        );
        send_message(&notification);
    }
}

// ===========================================================================
// Compiler integration
// ===========================================================================

/// What `canon check` says of `source`, the text of the file at `path`:
/// every declaration that does not read, or else what the program gets
/// wrong. A file with no entry is checked as a library's.
fn check_source(source: &str, path: &str) -> Vec<CanonError> {
    let path = Path::new(path);
    let path = path.canonicalize().unwrap_or(path.to_path_buf());
    // What is fetched or generated is not the reader's to repair.
    if is_packaged(&path) {
        return vec![];
    }
    let (_, unread) = declarations(&[(source, file_id_of(&path))]).remove(0);
    if !unread.is_empty() {
        return unread;
    }
    // The prelude is checked as the compiler is built.
    if is_bundled(&path) {
        let laid = format(source).ok();
        let error = laid.and_then(|laid| format_error(source, &laid, file_id_of(&path)));
        return error.into_iter().collect();
    }
    match load_open(&path, source) {
        Ok(loaded) => { checker::check_loaded(&loaded).into_iter() }
            .filter(|e| is_in(e, &path))
            .collect(),
        Err(error) if is_in(&error, &path) => vec![error],
        // Another file stops the reading: the open one says which.
        Err(error) => {
            let other = crate::error::file_path(error.span().file).unwrap_or_default();
            let message = format!("`{other}`: {}", error.message());
            let span = Default::default();
            vec![CanonError::CheckError { message, span }]
        }
    }
}

/// Whether `error` is in the file at `path`, or in none.
fn is_in(error: &CanonError, path: &Path) -> bool {
    let file = error.span().file;
    file == 0 || crate::error::file_path(file).is_some_and(|p| Path::new(&p) == path)
}
