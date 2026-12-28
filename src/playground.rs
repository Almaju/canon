//! The compiler's browser entry point — `canon` compiled to
//! `wasm32-unknown-unknown` and driven from JavaScript.
//!
//! The docs site's playground and its click-to-run snippets compile Canon
//! in the page: there is no build step and no server. Everything the
//! compiler needs is already in the binary (the standard library is baked
//! in by `build.rs`), except `canonc.wasm`, the part written in Canon: the
//! host runs it beside this module and answers for it (`feedback`, the one
//! import). It hands source bytes and gets a component back.
//!
//! The ABI is five functions and a tag byte:
//!
//! ```text
//! canon_alloc(len)        -> ptr    // write the source here
//! canon_format(ptr, len)            // leaves canonical source in the result
//! canon_compile(ptr, len)           // leaves a component in the result
//! canon_result_ptr()      -> ptr    // result[0] tags the rest:
//! canon_result_len()      -> len    //   0 = diagnostics, UTF-8 text
//!                                   //   1 = the payload (see each fn)
//! ```
//!
//! Reading the result is its own pair of calls rather than a length
//! returned from the work, because the interesting case is the one that
//! never returns. A panic aborts — that is `wasm32-unknown-unknown`'s
//! strategy — and traps into the host with the instance's memory still
//! readable, so the hook leaves its message in the same buffer and the
//! host reads it back the same way. The trap becomes a diagnostic
//! instead of `unreachable`. The host also throws the instance away
//! after each round, which is why nothing here has to reset.
//!
//! `canon_format` exists because canonical format is a compiler phase,
//! not a lint: unformatted source is a *checker error*, so a playground
//! that only compiled would spend its life reporting spacing. The page
//! formats what you typed and then compiles that, which is also the
//! honest demonstration — one shape per program, applied as you watch.

use crate::{checker, codegen, loader};
use std::cell::RefCell;
use std::path::Path;

/// Name the playground reports errors against. A playground program is
/// one file with no directory around it.
const ENTRY: &str = "playground.can";

const TAG_DIAGNOSTICS: u8 = 0;
const TAG_PAYLOAD: u8 = 1;

#[link(wasm_import_module = "canonc")]
extern "C" {
    /// The export of `canonc.wasm` of that name. The host writes what it
    /// answers in a `canon_alloc`, and gives its address and its length as
    /// one number: 0 when it trapped.
    fn feedback(phase: *const u8, phase_len: usize, source: *const u8, source_len: usize) -> u64;
}

/// What `canonc` answers `source` in `phase`, as `codegen::canonc` asks it.
pub(crate) fn said(phase: &str, source: String) -> Option<String> {
    let answer = unsafe { feedback(phase.as_ptr(), phase.len(), source.as_ptr(), source.len()) };
    let (ptr, len) = ((answer >> 32) as usize, answer as u32 as usize);
    if ptr == 0 {
        return None;
    }
    String::from_utf8(unsafe { Vec::from_raw_parts(ptr as *mut u8, len, len) }).ok()
}

/// What `canonc` answers, which no disk keeps here.
pub(crate) fn kept(phase: &str, question: String) -> Option<String> {
    said(phase, question)
}

/// What `ask` gives of each of `asked`, one after the other: a page has no
/// thread to start.
pub(crate) fn at_once<T, A>(asked: &[T], ask: impl Fn(&T) -> A) -> Vec<A> {
    asked.iter().map(ask).collect()
}

thread_local! {
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_result(tag: u8, body: &[u8]) {
    RESULT.with(|cell| {
        let mut out = cell.borrow_mut();
        out.clear();
        out.push(tag);
        out.extend_from_slice(body);
    })
}

#[no_mangle]
pub extern "C" fn canon_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub extern "C" fn canon_format(ptr: *const u8, len: usize) {
    let Some(source) = source_of(ptr, len) else {
        return;
    };
    match crate::written::format(source) {
        Ok(canonical) => set_result(TAG_PAYLOAD, canonical.as_bytes()),
        Err(err) => set_result(TAG_DIAGNOSTICS, render(&[err]).as_bytes()),
    }
}

#[no_mangle]
pub extern "C" fn canon_compile(ptr: *const u8, len: usize) {
    let Some(source) = source_of(ptr, len) else {
        return;
    };
    let loaded = match loader::load_text(Path::new(ENTRY), source) {
        Ok(loaded) => loaded,
        Err(err) => return set_result(TAG_DIAGNOSTICS, render(&[err]).as_bytes()),
    };
    let errors = checker::check_loaded(&loaded);
    if !errors.is_empty() {
        return set_result(TAG_DIAGNOSTICS, render(&errors).as_bytes());
    }
    match codegen::generate(&loaded, None) {
        Ok(component) => set_result(TAG_PAYLOAD, &component),
        Err(why) => set_result(TAG_DIAGNOSTICS, format!("canonc: {why}").as_bytes()),
    }
}

/// Borrows the host-written source, installing the panic hook on the way
/// in. `None` means the result buffer already holds the diagnostic.
fn source_of<'a>(ptr: *const u8, len: usize) -> Option<&'a str> {
    std::panic::set_hook(Box::new(|info| {
        set_result(
            TAG_DIAGNOSTICS,
            format!("compiler panic: {info}").as_bytes(),
        );
    }));
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    match std::str::from_utf8(bytes) {
        Ok(source) => Some(source),
        Err(_) => {
            set_result(TAG_DIAGNOSTICS, b"source is not valid UTF-8");
            None
        }
    }
}

#[no_mangle]
pub extern "C" fn canon_result_ptr() -> *const u8 {
    RESULT.with(|cell| cell.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn canon_result_len() -> usize {
    RESULT.with(|cell| cell.borrow().len())
}

/// One diagnostic per line, in the CLI's `path:line:column: message`
/// shape (`print_error` in `src/main.rs`) so the same error reads the
/// same way in a terminal and in the page.
fn render(errors: &[crate::error::CanonError]) -> String {
    errors
        .iter()
        .map(|err| {
            let span = err.span();
            let path = crate::error::file_path(span.file);
            format!(
                "{}:{}:{}: {}",
                path.as_deref().unwrap_or(ENTRY),
                span.line,
                span.column,
                err.message()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
