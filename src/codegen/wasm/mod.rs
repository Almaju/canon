/// Canon WASM codegen — emits a self-contained core module which
/// `wit-component` then makes a **Component Model** component (WASI
/// Preview 3) — see `component`.
///
/// The core module:
///   - Owns its linear memory, bump pointer and `cabi_realloc`.
///   - Imports six canonical-ABI builtins from `"wasi:cli/stdout"` —
///     `write-via-stream`, `stream-new`, `stream-write`,
///     `stream-drop-writable`, `future-drop-readable` and `future-read`.
///     `print_str` stitches the first five into the native WASI P3
///     stdout sequence so the produced `.wasm` is portable to any
///     compliant Component Model runtime (no `canon:*` host bridge
///     required for output); `Printed` pumps a stream through them and
///     reads the completion (`emit_stream_write`).
///   - Exports the entry as `[async-lift-stackful]wasi:cli/run@…#run`; the
///     `result<_, _>` discriminant (0 = Ok, 1 = Err) travels through
///     `task.return`. `mvp::lower` then rewrites the module onto the
///     default async ABI before it becomes a component.
///
/// Memory layout (shared with the host via the lowered import):
///   [0  .. 16]  reserved (was fd_write scratch in the WASI P1 era; kept for
///               alignment but unused now)
///   [16 .. 32]  int-to-string buffer (grows ← from 32)
///   [32]        '\n' byte (appended to int prints)
///   [64 ..   ]  string literal data (UTF-8, packed)
///   [65536 .. ] bump heap (grows → for union/product/list values)
use std::collections::HashMap;

use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, GlobalSection, GlobalType, ImportSection, Instruction, MemArg,
    MemorySection, MemoryType, Module, TypeSection, ValType,
};

use crate::ast::{
    ArmLiteral, Block, Expr, FunctionDef, Item, MatchArm, Module as OModule, TypeExpr,
};

mod builtins;
mod compile;
pub(crate) mod component;
mod construct;
pub(crate) mod decode;
mod dispatch;
mod effects;
mod extern_imports;
mod http;
mod library;
mod lists;
mod literals;
mod mvp;
mod stream;
mod strings;
pub(super) mod tail;
mod ty;
mod web;

use extern_imports::{
    collect_extern_imports, func_input_types, fused_imports, in_wit_order, is_self_ctor,
    number_externs, ExternImport, FileImport, FileWriteImport, HttpSendImport, IndirectReturnShape,
    ParamLowering,
};
use http::generate_http_core_module;
use strings::{extra_locals_decl, max_arm_depth, FuncInfo, LocalScope, StringTable};
use ty::*;
use web::generate_web_core_module;

// ── Memory constants ──────────────────────────────────────────────────────────
const MEM_NEWLINE: u32 = 32; // the shared '\n' byte `.print` appends
const MEM_STR_START: u32 = 64;

/// A load or store immediate into the module's one linear memory.
pub(super) fn mem_arg(offset: u64, align: u32) -> MemArg {
    MemArg {
        offset,
        align,
        target: wasm_encoder::MemArgTarget::Memory(0),
        ordering: None,
    }
}

/// Given the number of bytes packed into the static string pool, returns the
/// page-aligned address where the bump heap begins (just past the packed
/// data) and the number of 64 KiB pages memory needs: enough to hold the
/// string data plus one page of heap headroom. A data-heavy program — the
/// docs site bakes every `.md` page in, ~160 KB — would otherwise overrun a
/// fixed page count (instantiation traps) or let the heap grow into its own
/// string constants.
pub(super) fn heap_layout(data_len: usize) -> (u32, u32) {
    let data_end = MEM_STR_START + data_len as u32;
    let heap_start = (data_end + 0xFFFF) & !0xFFFF;
    (heap_start, heap_start / 0x1_0000 + 1)
}

// ── Function index constants ──────────────────────────────────────────────
// The imports section starts with the six `wasi:cli/stdout` canonical
// builtins at indices 0..5, followed by every `extern Wasm` declaration
// from the user program (sorted alphabetically by
// `interface@version#fn-name`, each followed by the stream builtins it
// drains through — `ExternImport::import_slots`), followed by the
// async-runtime waitable intrinsics. Compiled functions start right
// after that block, so their indices depend on how many extern imports
// the program has. `WasmGen` populates the dynamic offsets below in
// `new()`.
//
// `print_str` stitches these five into the canonical-ABI sequence for
// writing a byte buffer to stdout (see `build_print_str`).
/// The core import module the stdout builtins live under.
const STDOUT_MODULE: &str = "wasi:cli/stdout@0.3.3";
const FN_STDOUT_WRITE_VIA_STREAM: u32 = 0; // (i32) -> i32
const FN_STDOUT_STREAM_NEW: u32 = 1; // () -> i64
const FN_STDOUT_STREAM_WRITE: u32 = 2; // (i32, i32, i32) -> i32
const FN_STDOUT_STREAM_DROP_WRITABLE: u32 = 3; // (i32) -> ()
const FN_STDOUT_FUTURE_DROP_READABLE: u32 = 4; // (i32) -> ()
const FN_STDOUT_FUTURE_READ: u32 = 5; // (i32, i32) -> i32  (CLI mode; HTTP imports it last)
/// The core import module of `wasi:cli/stderr`, which `Eprint` writes
/// to. Its stream and future are the same component types as stdout's,
/// so stdout's builtins serve them.
const STDERR_MODULE: &str = "wasi:cli/stderr@0.3.3";
const FN_STDERR_WRITE_VIA_STREAM: u32 = 6; // (i32) -> i32  (CLI mode only)
const FIRST_EXTERN_IMPORT_FN: u32 = 7; // first index of a user `extern Wasm` import

// ── HTTP-mode import indices ─────────────────────────────────────────
// In HTTP encoder mode (`http_mode`, see `compile_http`) the import
// space is fixed: the five stdout builtins keep indices 0..4 (under
// `wit-component` naming conventions), then the `wasi:http/types`
// functions/intrinsics plus the task-return intrinsic for the
// async-stackful `handle` lift. The program's own extern imports start
// at `HTTP_FIRST_EXTERN_IMPORT_FN`, then the waitable intrinsics, as in
// CLI mode.
const FN_HTTP_FIELDS_CTOR: u32 = 5; // [constructor]fields          () -> i32
const FN_HTTP_RESPONSE_NEW: u32 = 6; // [static]response.new        (i32 x5) -> ()
const FN_HTTP_FUTURE_NEW: u32 = 7; // [future-new-1][static]response.new  () -> i64
const FN_HTTP_FUTURE_WRITE: u32 = 8; // [future-write-1]… (sync)    (i32,i32) -> i32
const FN_HTTP_FUTURE_DROP_READABLE: u32 = 9; // [future-drop-readable-2]…  (i32) -> ()
const FN_HTTP_FUTURE_DROP_WRITABLE: u32 = 10; // [future-drop-writable-1]… (i32) -> ()
const FN_HTTP_REQUEST_DROP: u32 = 11; // [resource-drop]request      (i32) -> ()
const FN_HTTP_SET_STATUS: u32 = 12; // [method]response.set-status-code (i32,i32) -> i32
const FN_HTTP_STREAM_NEW: u32 = 13; // [stream-new-0][static]response.new () -> i64
const FN_HTTP_STREAM_WRITE: u32 = 14; // [stream-write-0]… (sync)   (i32,i32,i32) -> i32
const FN_HTTP_STREAM_DROP_WRITABLE: u32 = 15; // [stream-drop-writable-0]… (i32) -> ()
const FN_HTTP_TASK_RETURN: u32 = 16; // [task-return]handle
const FN_HTTP_GET_PATH: u32 = 17; // [method]request.get-path-with-query (i32,i32) -> ()
const FN_HTTP_FIELDS_APPEND: u32 = 18; // [method]fields.append (i32 x6) -> ()
const FN_HTTP_GET_METHOD: u32 = 19; // [method]request.get-method (i32,i32) -> ()

/// `[static]request.consume-body`, then the intrinsics its `res` future
/// (index 0), body stream (1) and trailers future (2) need — the
/// request body as a `Stream<String>` (`compile_builtin_method`'s
/// `body` arm).
const FN_HTTP_CONSUME_BODY: u32 = 20; // (i32 request, i32 res-reader, i32 ret) -> ()
const FN_HTTP_RES_FUTURE_NEW: u32 = 21; // [future-new-0]…  () -> i64
const FN_HTTP_RES_FUTURE_WRITE: u32 = 22; // [future-write-0]… (i32,i32) -> i32
const FN_HTTP_RES_FUTURE_DROP_WRITABLE: u32 = 23; // [future-drop-writable-0]… (i32) -> ()
const FN_HTTP_BODY_READ: u32 = 24; // [stream-read-1]… (i32,i32,i32) -> i32
const FN_HTTP_BODY_DROP_READABLE: u32 = 25; // [stream-drop-readable-1]… (i32) -> ()
const FN_HTTP_BODY_TRAILERS_DROP_READABLE: u32 = 26; // [future-drop-readable-2]… (i32) -> ()
const FN_HTTP_GET_HEADERS: u32 = 27; // [method]request.get-headers (i32) -> i32
const FN_HTTP_FIELDS_GET: u32 = 28; // [method]fields.get (i32 x4) -> ()
const FN_HTTP_FIELDS_DROP: u32 = 29; // [resource-drop]fields (i32) -> ()
const HTTP_FIRST_EXTERN_IMPORT_FN: u32 = 30;

// ── Web-mode import indices ──────────────────────────────────────────
// In web encoder mode (`compile_web`, see the web target, docs/src/reference/web-target.md) the import
// space is just the five stdout builtins at 0..4 — the bundled JS host
// (`canon-web.js`) stubs them onto `console.log`. Defined functions
// start right after.
const WEB_BASE_DEFINED: u32 = 5;

// Fixed scratch addresses used by HTTP-mode response construction.
// `build_http_response` runs *inside* the user function; the sync
// body/trailer writes must happen *after* `task.return` hands the
// response to the host (they block until the host consumes them), so
// construction stashes the write-phase state at fixed addresses for
// the `handle` wrapper to pick up. Addresses 0..32 are otherwise
// unused ('\n' at 32, strings from 64) and no user code runs between
// the stores and the loads.
const MEM_HTTP_BODY_WRITER: u32 = 0; // contents-stream writer (0 = no body)
const MEM_HTTP_BODY_PTR: u32 = 4;
const MEM_HTTP_BODY_LEN: u32 = 8;
const MEM_HTTP_TRAILERS_WRITER: u32 = 12;
const MEM_HTTP_RET: u32 = 16; // response.new tuple ret
const MEM_HTTP_TRAILERS_ZERO: u32 = 40; // `ok(none)`: 16 zero bytes, never written
/// The canonical-ABI size of the `wasi:http` futures a body is closed
/// with (`future<result<option<trailers>, error-code>>` and
/// `future<result<_, error-code>>`): the host bounds-checks a
/// `future.write` buffer against all of it, not just the `ok` written.
const HTTP_FUTURE_RESULT_SIZE: i32 = 40;
const MEM_HTTP_BODY_CONSUMED: u32 = 56; // 1 once `body` moved the request into `consume-body`
const MEM_HTTP_BODY_STAGE: u32 = 60; // a `Chunks` body's stream stage (0 = the body is a string)

// ── Type index constants (pre-defined) ──────────────────────────────
const TY_PRINT_STR: u32 = 0; // (i32,i32) → ()  — print_str body / waitable.join
const TY_PRINT_BOOL: u32 = 1; // (i32) → ()  — also stdout-builtin (i32) -> () slot
                              // `run` is lifted as an *async stackful* function at the component level so
                              // nested calls to `extern Wasm.async` can suspend on `waitable-set.wait`
                              // without tripping wasmtime's "cannot block a synchronous task" check.
                              // The async-stackful lift delivers the result via `task.return(…)` rather
                              // than the function's wasm return value, so `run`'s core signature is
                              // `() -> ()`.
const TY_RUN: u32 = 2; // () → ()
const TY_ALLOC: u32 = 3; // (i32) → (i32)
                         // WASI stdout canonical-ABI builtin signatures (declared after the
                         // pre-existing TY_* slots so user types still start at a stable offset).
const TY_STDOUT_WRITE_VIA_STREAM: u32 = 4; // (i32) → (i32)
const TY_STDOUT_STREAM_NEW: u32 = 5; // () → (i64)
const TY_STDOUT_STREAM_WRITE: u32 = 6; // (i32, i32, i32) → (i32)
                                       // `waitable-set.new` needs `() -> i32`. `TY_RUN` used to fit but is now
                                       // `() -> ()` because `run` is lifted as an *async-stackful* function
                                       // (result delivered via `task.return`).
const TY_HANDLE_RETURN: u32 = 7; // () → (i32)
const TY_USER_START: u32 = 8; // first dynamic user type

// ── Global index constants ──────────────────────────────────────────────────────────
// The bump pointer `$alloc` and `cabi_realloc` share, which keeps
// Canon-allocated heap data and host-allocated string returns in a
// single coherent heap.
const GLOBAL_BUMP_PTR: u32 = 0;
/// The end of the list whose copy reserved room behind it, and the end
/// of that room (`emit_list_room`). Both start at 0, which no list ends.
const GLOBAL_LIST_TAIL: u32 = 1;
const GLOBAL_LIST_SPARE: u32 = 2;

/// The heap's globals, in the order their constants number them.
fn heap_globals(heap_start: u32) -> GlobalSection {
    let mut globals = GlobalSection::new();
    for start in [heap_start, 0, 0] {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(start as i32),
        );
    }
    globals
}

struct WasmGen<'m> {
    ast: &'m OModule,
    strings: StringTable,

    // Type definitions: name → body TypeExpr (from AST TypeDef items)
    type_defs: HashMap<String, TypeExpr>,

    // For each union type: sorted list of variant names
    union_variants: HashMap<String, Vec<String>>, // union_name → [variant1, variant2, ...]

    // For each variant name: which union it belongs to
    variant_parent: HashMap<String, String>, // variant → union_type_name

    // For each variant name: its discriminant tag (alphabetical order within the union)
    variant_tag: HashMap<String, u32>,

    // User function table: (Option<receiver_type_name>, method_name) → FuncInfo
    func_table: HashMap<(Option<String>, String), FuncInfo>,
    /// Commands, keyed `(receiver type, message)`: `Map * Insert => Map`
    /// is `("Map", "Insert")`. Kept out of `func_table` so a command
    /// never reads as a constructor-family member of its type — it is
    /// reached only by piping a value into its message.
    commands: HashMap<(String, String), FuncInfo>,

    // Every compiled user function in func-index order: (func_idx,
    // type_idx, def). The single source of truth for the emitted
    // function and code sections — `func_table` is a *lookup* structure
    // whose keys can collide (constructor families register several
    // bodies for one type name; the commutative aliases point several
    // keys at one body), so deriving section contents from it lets the
    // function-section and code-section lengths drift apart, which is
    // invalid wasm. This list cannot: one entry per compiled body.
    compiled_user_funcs: Vec<(u32, u32, FunctionDef)>,

    // WASM type deduplication
    user_type_sigs: Vec<(Vec<ValType>, Vec<ValType>)>, // index 0 → TY_USER_START
    user_type_map: HashMap<(Vec<ValType>, Vec<ValType>), u32>, // → absolute type idx

    /// User `extern Wasm` declarations, in the order they appear in the
    /// emitted core module's import section (sorted by `core_namespace`, then
    /// `fn_name`, so the order is deterministic).
    extern_imports: Vec<ExternImport>,
    /// The decoders the externs' indirect results go through — see
    /// `decode`.
    decoders: decode::Decoders,

    // Dynamic function indices in the core module's index space. These are
    // computed in `new()` once the extern import slots are known. After
    // the imports block (6 stdout builtins + N extern slots + 7
    // intrinsics), defined functions follow.
    //
    // The waitable intrinsics implement the canonical-ABI async-wait
    // sequence emitted by `emit_async_call` for the not-Returned status
    // path. They're imported under `$root` by the names `wit-component`
    // gives the canon intrinsics, unconditionally, so the import section
    // is shape-stable regardless of program content.
    //
    // `task.return` is grouped here too — it's needed by `run`'s async
    // stackful lift to deliver the `result<_, _>` value (since async
    // lift bodies don't return values directly).
    fn_waitable_set_new: u32,   // `()         -> i32`
    fn_waitable_join: u32,      // `(i32, i32) -> ()`   (waitable, set)
    fn_waitable_set_wait: u32,  // `(i32, i32) -> i32`  (set, payload-area) -> event-code
    fn_waitable_set_drop: u32,  // `(i32)      -> ()`   (set)
    fn_subtask_drop: u32,       // `(i32)      -> ()`   (subtask)
    fn_task_return: u32,        // `(i32)      -> ()`   (discriminant for result<_,_>)
    fn_stdout_future_read: u32, // `(i32, i32) -> i32`  (future, ptr) -> state
    fn_subtask_cancel: u32,     // `(i32)      -> i32`  (subtask) -> new state
    //                                                  Used by `compile_race` to
    //                                                  abandon the loser. The
    //                                                  i32 result is the new
    //                                                  CallState; we drop it.
    fn_print_str: u32,
    /// `print_str` to standard error: a CLI program's own helper; an
    /// HTTP service and a web app write both through `print_str`.
    fn_eprint_str: u32,
    fn_alloc: u32,
    fn_start: u32, // exported as "run"
    /// Byte-wise lexicographic string compare returning -1/0/1 —
    /// backs `String.lt/le/gt/ge/ne` (and the alphabetical-order rule
    /// the language is built on). Core signature:
    /// `(ptr1, len1, ptr2, len2) -> i32`.
    fn_str_cmp: u32,
    /// `(list_ptr, count, slot: i64) -> (ptr, count)` — fresh list
    /// with `slot` appended. The call site packs the element into the
    /// 8-byte slot (i64 as-is; strings as `ptr | len << 32`, matching
    /// the `build_list_literal` layout).
    fn_list_append: u32,
    /// `(ptr1, count1, ptr2, count2) -> (ptr, count)` — fresh list
    /// with the second list's slots after the first's.
    fn_list_concat: u32,
    fn_str_concat: u32,
    fn_user_start: u32,
    /// The first decoder, defined after the user functions (and
    /// `cabi_realloc` where there is one), one per `decoders` entry.
    fn_decoders: u32,
    /// `$stream_next`, defined after the decoders; the stage functions follow
    /// it in slot order — see `stream`.
    fn_stream_next: u32,
    /// The stream stages the compiled bodies pull through, by table
    /// slot. Slot 0 is `Done`, so the table and `$stream_next` always
    /// exist.
    stream_stages: Vec<stream::Stage>,
    /// The union the function being compiled returns, by name: where a
    /// `?` exit lands (see `compile_try`).
    cur_fn_return_union: Option<String>,
    /// The type the function being compiled declares it returns, by
    /// name: the constructor a payload-less `?` exit goes through.
    cur_fn_return_name: Option<String>,
    /// Compiling the CLI entry's body, inlined into `run`: a `?` exit
    /// finishes the run (`finish_entry`) instead of returning.
    in_entry: bool,
    /// HTTP encoder mode: the module is self-contained (own memory,
    /// own bump global, exported `cabi_realloc`), imports follow
    /// `wit-component` naming conventions, and the entry export is
    /// `wasi:http/handler@…#handle` instead of `run`. Constructors
    /// `Headers()` / `Response(…)` compile to `wasi:http/types` calls.
    http_mode: bool,
    /// A library build: the constructors it exports, whose
    /// `task.return`s stand in `run`'s.
    library: Option<library::Plan>,
}

impl<'m> WasmGen<'m> {
    fn new(ast: &'m OModule) -> Self {
        let (extern_imports, decoders) = collect_extern_imports(ast);
        Self::assemble(ast, extern_imports, decoders, None)
    }

    /// A library's: its constructors at `roots` exported as
    /// `canon:<package>/<package>`.
    fn new_library(ast: &'m OModule, package: &str, roots: &[FunctionDef]) -> Result<Self, String> {
        let (extern_imports, mut decoders) = collect_extern_imports(ast);
        let imports = component::world_imports(ast);
        let probe = Self::probe(ast);
        let signature = |f: &FunctionDef| (probe.func_wasm_params(f), probe.func_wasm_results(f));
        let plan = library::Plan::new(ast, package, roots, imports, &signature, &mut decoders)?;
        Ok(Self::assemble(ast, extern_imports, decoders, Some(plan)))
    }

    /// A generator that has read `ast`'s types: what a function's core
    /// signature is, before anything compiles.
    fn probe(ast: &'m OModule) -> Self {
        let mut probe = Self::new(ast);
        probe.build_type_defs();
        probe.build_variant_info();
        probe
    }

    fn assemble(
        ast: &'m OModule,
        extern_imports: Vec<ExternImport>,
        decoders: decode::Decoders,
        library: Option<library::Plan>,
    ) -> Self {
        let n_externs: u32 = extern_imports.iter().map(ExternImport::import_slots).sum();
        // After the 6 stdout canonical-builtin imports (FN_STDOUT_*) at
        // indices 0..5, stderr's `write-via-stream` at 6 and the N extern
        // Wasm import slots at 7..7+N, the
        // next block is the 6 waitable intrinsics and `run`'s task-return
        // (a library's exports' instead), then the defined functions
        // follow.
        let base_waitable = FIRST_EXTERN_IMPORT_FN + n_externs; // = 7 + N
        let task_returns = library.as_ref().map_or(1, library::Plan::task_returns);
        let base_defined = base_waitable + 6 + task_returns;
        WasmGen {
            ast,
            strings: StringTable::new(),
            type_defs: HashMap::new(),
            union_variants: HashMap::new(),
            variant_parent: HashMap::new(),
            variant_tag: HashMap::new(),
            func_table: HashMap::new(),
            commands: HashMap::new(),
            compiled_user_funcs: Vec::new(),
            user_type_sigs: Vec::new(),
            user_type_map: HashMap::new(),

            extern_imports,
            decoders,
            fn_waitable_set_new: base_waitable,
            fn_waitable_join: base_waitable + 1,
            fn_waitable_set_wait: base_waitable + 2,
            fn_waitable_set_drop: base_waitable + 3,
            fn_subtask_drop: base_waitable + 4,
            fn_stdout_future_read: FN_STDOUT_FUTURE_READ,
            fn_subtask_cancel: base_waitable + 5,
            fn_task_return: base_waitable + 6,
            fn_print_str: base_defined,
            fn_alloc: base_defined + 1,
            fn_start: base_defined + 2,
            fn_str_cmp: base_defined + 3,
            fn_list_append: base_defined + 4,
            fn_list_concat: base_defined + 5,
            fn_str_concat: base_defined + 6,
            fn_eprint_str: base_defined + 7,
            fn_user_start: base_defined + 8,
            fn_decoders: 0,
            fn_stream_next: 0,
            stream_stages: vec![stream::Stage::Done],
            cur_fn_return_union: None,
            cur_fn_return_name: None,
            in_entry: false,
            http_mode: false,
            library,
        }
    }

    fn build_type_defs(&mut self) {
        for item in self.ast.items.iter() {
            if let Item::TypeDef(td) = item {
                self.type_defs.insert(td.name.name.clone(), td.body.clone());
            }
        }
    }

    /// Whether no type declares the variant `name`: it carries nothing.
    fn is_bare_variant(&self, name: &str) -> bool {
        !self.type_defs.contains_key(name)
            && !crate::checker::is_primitive_type_name(name)
            && !matches!(name, "Byte" | "Stream")
    }

    fn build_variant_info(&mut self) {
        for (name, body) in &self.type_defs {
            if let TypeExpr::Union { variants, .. } = body {
                let mut names: Vec<String> = variants
                    .iter()
                    .filter_map(|v| {
                        if let TypeExpr::Named { name, .. } = v {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                names.sort();
                for (tag, variant_name) in names.iter().enumerate() {
                    self.variant_parent
                        .insert(variant_name.clone(), name.clone());
                    self.variant_tag.insert(variant_name.clone(), tag as u32);
                }
                self.union_variants.insert(name.clone(), names);
            }
        }
        // A variant two unions share (`Missing` in `Shape = Area +
        // Missing` and `Report = Missing + Shown`) has no one parent: its
        // value is the variant's own, injected into a union where the
        // pipe names it (`inject_union_variant`). So is a primitive's, an
        // `Int` of `Tried = Int | Text`. One that no type
        // declares has no value of its own: bare, it is its first union's.
        let mut parents: HashMap<&String, usize> = HashMap::new();
        for names in self.union_variants.values() {
            for n in names {
                *parents.entry(n).or_default() += 1;
            }
        }
        let shared: Vec<String> = parents
            .into_iter()
            .filter(|(n, count)| *count > 1 || crate::checker::is_primitive_type_name(n))
            .map(|(n, _)| n.clone())
            .collect();
        for n in shared {
            self.variant_parent.remove(&n);
        }
        for item in self.ast.items.iter().rev() {
            let Item::TypeDef(td) = item else { continue };
            let names = self.union_variants.get(&td.name.name);
            for (tag, n) in names.into_iter().flatten().enumerate() {
                if self.is_bare_variant(n) {
                    self.variant_parent.insert(n.clone(), td.name.name.clone());
                    self.variant_tag.insert(n.clone(), tag as u32);
                }
            }
        }

        // Built-in: Bool = False + True
        self.union_variants.insert(
            "Bool".to_string(),
            vec!["False".to_string(), "True".to_string()],
        );
        self.variant_parent
            .insert("False".to_string(), "Bool".to_string());
        self.variant_parent
            .insert("True".to_string(), "Bool".to_string());
        self.variant_tag.insert("False".to_string(), 0);
        self.variant_tag.insert("True".to_string(), 1);

        // Built-in: Option = None + Some (alphabetical)
        self.union_variants.insert(
            "Option".to_string(),
            vec!["None".to_string(), "Some".to_string()],
        );
        self.variant_parent
            .insert("None".to_string(), "Option".to_string());
        self.variant_parent
            .insert("Some".to_string(), "Option".to_string());
        self.variant_tag.insert("None".to_string(), 0);
        self.variant_tag.insert("Some".to_string(), 1);

        // Built-in: Result = Err + Ok (alphabetical)
        self.union_variants.insert(
            "Result".to_string(),
            vec!["Err".to_string(), "Ok".to_string()],
        );
        self.variant_parent
            .insert("Err".to_string(), "Result".to_string());
        self.variant_parent
            .insert("Ok".to_string(), "Result".to_string());
        self.variant_tag.insert("Err".to_string(), 0);
        self.variant_tag.insert("Ok".to_string(), 1);

        // Newtype aliases of unions inherit their variant set so that
        // dispatching on a value whose static type is the alias resolves
        // correctly. E.g. `MessageContent = Option<Content>` is
        // registered with the same variants as `Option`, letting
        // `someMessageContent.(None => ..., Some<Content> => ...)`
        // compile through the same `emit_union_dispatch` path as a raw
        // `Option`.
        //
        // The alias chain is walked through `type_defs` until we hit a
        // name that's already in `union_variants` (either a user union
        // or a builtin like `Option`/`Result`/`Bool`). The bound of 20
        // hops guards against a malformed cyclic alias.
        let alias_defs: Vec<(String, String)> = self
            .type_defs
            .iter()
            .filter_map(|(alias_name, body)| {
                if let TypeExpr::Named { name: target, .. } = body {
                    Some((alias_name.clone(), target.clone()))
                } else {
                    None
                }
            })
            .collect();
        for (alias_name, initial_target) in alias_defs {
            if self.union_variants.contains_key(&alias_name) {
                continue; // already a union itself, not an alias
            }
            let mut current = initial_target;
            for _ in 0..20 {
                if let Some(variants) = self.union_variants.get(&current) {
                    let variants = variants.clone();
                    self.union_variants.insert(alias_name.clone(), variants);
                    break;
                }
                match self.type_defs.get(&current) {
                    Some(TypeExpr::Named { name: next, .. }) => current = next.clone(),
                    _ => break,
                }
            }
        }
    }

    fn collect_all_strings(&mut self) {
        for item in self.ast.items.iter() {
            if let Item::Function(f) = item {
                self.collect_strings_block(&f.body);
            }
        }
    }

    fn collect_strings_block(&mut self, block: &Block) {
        for expr in &block.exprs {
            self.collect_strings_expr(expr);
        }
    }
    fn collect_strings_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::StringLit { value, .. } => {
                // Literals are stored *without* a trailing newline. `.print`
                // on a string emits its own `\n` (see `emit_print`), giving
                // host-returned strings and literals identical output.
                self.strings.intern(value);
            }
            Expr::JsonLit { parts, .. } => {
                // Intern every Static fragment so the `compile_expr`
                // path — which lowers a mixed JsonLit to a concat
                // chain over synthesized `StringLit`s — finds each
                // fragment in the intern table. Recurse into Interp
                // expressions so their strings are also interned.
                for p in parts {
                    match p {
                        crate::ast::LitPart::Static(s) => {
                            self.strings.intern(s);
                        }
                        crate::ast::LitPart::Interp(e) => self.collect_strings_expr(e),
                    }
                }
            }
            Expr::HtmlLit { parts, .. } => {
                // Same as JsonLit: pre-intern Static fragments for the
                // concat-chain lowering, recurse into interpolations.
                for p in parts {
                    match p {
                        crate::ast::LitPart::Static(s) => {
                            self.strings.intern(s);
                        }
                        crate::ast::LitPart::Interp(e) => self.collect_strings_expr(e),
                    }
                }
            }
            Expr::FormatLit { parts, .. } => {
                // Pre-intern Static fragments for the concat-chain
                // lowering; recurse into interpolation holes.
                for p in parts {
                    match p {
                        crate::ast::LitPart::Static(s) => {
                            self.strings.intern(s);
                        }
                        crate::ast::LitPart::Interp(e) => self.collect_strings_expr(e),
                    }
                }
            }
            Expr::FieldAccess { receiver, .. } => self.collect_strings_expr(receiver),
            Expr::MethodCall { receiver, args, .. } => {
                self.collect_strings_expr(receiver);
                for a in args {
                    self.collect_strings_expr(a);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.collect_strings_expr(scrutinee);
                for arm in arms {
                    self.collect_strings_block(&arm.body);
                }
            }
            Expr::Lambda { body, .. } => self.collect_strings_block(body),
            Expr::Constructor { args, .. } => {
                for a in args {
                    self.collect_strings_expr(a);
                }
            }
            Expr::ProductValue { fields, .. } => {
                for f in fields {
                    self.collect_strings_expr(f);
                }
            }
            Expr::Try { inner, .. } => self.collect_strings_expr(inner),
            _ => {}
        }
    }

    fn assign_func_indices(&mut self) {
        // 1. Extern Wasm imports: register them in the func table so method
        //    calls find them. Their core function indices were already
        //    assigned by `collect_extern_imports`.
        let extern_imports = self.extern_imports.clone();
        for ext in &extern_imports {
            // Always register the core wasm type so the import section can
            // look it up later. For async externs this is the
            // `(flat_params, ret_ptr?) -> i32` async-lower shape (per
            // wasmparser's `Abi::LowerAsync`); for sync externs it's the
            // flat-scalar / indirect-return shape computed by
            // `collect_extern_imports`.
            let type_idx = self.get_or_add_wasm_type(&ext.params, &ext.results);
            // Find the AST function so we can pull its receiver type and
            // Canon return type — needed for proper method dispatch.
            let Some(func) = self.ast.items.iter().find_map(|item| {
                if let Item::Function(f) = item {
                    if let Some(e) = &f.extern_wasm {
                        if e.path == ext.full_path {
                            return Some(f);
                        }
                    }
                }
                None
            }) else {
                continue;
            };
            let result_ty = self.resolve_return_ty(func);
            let key = (
                func.receiver.as_ref().map(|r| r.name.clone()),
                func.name.name.clone(),
            );
            // The Canon-side result type depends on the indirect-return
            // shape: a bare `String` return is `Ty::Str`, while a
            // `Result<Ok, Err>` (both string-aliased) becomes
            // `Ty::NamedPtrOf("Result", ok_name, err_name)` so `?` and
            // dispatch arms can extract the string payload with the right
            // Canon-level type on either branch.
            let surface_result_ty = match &ext.indirect_return {
                Some(IndirectReturnShape::Decoded { .. }) => {
                    self.decoded_surface_ty(&func.return_ty, result_ty)
                }
                Some(
                    IndirectReturnShape::ByteStream { ok_name, err_name }
                    | IndirectReturnShape::HttpSend { ok_name, err_name }
                    | IndirectReturnShape::FileRead { ok_name, err_name }
                    | IndirectReturnShape::FileWrite { ok_name, err_name }
                    | IndirectReturnShape::FolderList { ok_name, err_name }
                    | IndirectReturnShape::StreamWrite { ok_name, err_name }
                    | IndirectReturnShape::TcpConnect { ok_name, err_name }
                    | IndirectReturnShape::TcpSend { ok_name, err_name }
                    | IndirectReturnShape::TcpReceive { ok_name, err_name },
                ) => Ty::NamedPtrOf("Result".to_string(), ok_name.clone(), err_name.clone()),
                None => result_ty,
            };
            let info = FuncInfo {
                func_idx: ext.func_idx,
                type_idx,
                result_ty: surface_result_ty,
                input_types: func_input_types(&in_wit_order(
                    func,
                    component::program_resolve(self.ast),
                    &self.type_defs,
                )),
                param_lowering: ext.param_lowering.clone(),
                narrow_result_signed: ext.narrow_result_signed,
                indirect_return: ext.indirect_return.clone(),
                bare_result: ext.bare_result,
                is_async: ext.is_async,
                spilled: ext.spilled,
                stream_read_fn: ext.stream_read_fn,
                stream_drop_readable_fn: ext.stream_drop_readable_fn,
                future_drop_readable_fn: ext.future_drop_readable_fn,
            };
            // A binding whose result is one of its inputs is a command
            // (`Bytes * Socket => Socket`, applied `socket -> Bytes(…)`).
            if let Some(command) = crate::ast::message_shape(func) {
                self.commands.insert(command, info);
                continue;
            }
            self.func_table.insert(key, info.clone());

            // Self-renamed constructors (parsed from `Name = (P) -> Name` or
            // `Name = (P) -> Result<Name, _>`) are also registered under
            // each input component `(P, Name)`, as a bodied constructor
            // is below: commutative calling lets any component pipe in
            // (`socket -> Delivered(payload)`).
            if is_self_ctor(func) {
                let recv_name = func
                    .receiver
                    .as_ref()
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                for param_name in param_component_names(func) {
                    let commutative_key = (Some(param_name), recv_name.clone());
                    self.func_table
                        .entry(commutative_key)
                        .or_insert_with(|| info.clone());
                }
            }
        }

        // 2. Compiled user functions: each gets the next available index.
        let mut idx = self.fn_user_start;
        for item in self.ast.items.iter() {
            if let Item::Function(func) = item {
                // Skip main (inlined into $start)
                if func.name.name == "main" && func.receiver.is_none() {
                    continue;
                }
                // Skip extern wasm declarations (handled above)
                if func.extern_wasm.is_some() {
                    continue;
                }
                // Skip trait type defs (Function-typed bodies)
                if let TypeExpr::Function { .. } = &func.return_ty { /* but still compile */ }

                let params = self.func_wasm_params(func);
                let results = self.func_wasm_results(func);
                let type_idx = self.get_or_add_wasm_type(&params, &results);
                // Surface result type: a `Result<A, B>` / `Option<A>`
                // return keeps its payload type names so `?` and
                // dispatch arms read the payload back in its own shape
                // via the `Ty::NamedPtrOf` path. The function body itself
                // returns an i32 pointer (via `build_result_ok` /
                // `build_option_some`) whose memory layout matches the
                // extern indirect-return area (tag at +0, payload at +4),
                // so no calling-convention change is needed — only the
                // type label.
                let result_ty = match resolve_alias_structural(&func.return_ty, &self.type_defs) {
                    TypeExpr::Named { name, generics, .. }
                        if (name == "Result" && generics.len() == 2)
                            || (name == "Option" && generics.len() == 1) =>
                    {
                        let ok = named_type_name(&generics[0]);
                        let err = generics
                            .get(1)
                            .and_then(named_type_name)
                            .or_else(|| ok.clone());
                        match (ok, err) {
                            (Some(ok), Some(err)) => Ty::NamedPtrOf(name.clone(), ok, err),
                            _ => self.resolve_return_ty(func),
                        }
                    }
                    _ => self.resolve_return_ty(func),
                };

                let key = (
                    func.receiver.as_ref().map(|r| r.name.clone()),
                    func.name.name.clone(),
                );
                let info = FuncInfo {
                    func_idx: idx,
                    type_idx,
                    result_ty,
                    input_types: func_input_types(func),
                    param_lowering: Vec::new(),
                    narrow_result_signed: None,
                    indirect_return: None,
                    bare_result: false,
                    is_async: false,
                    spilled: 0,
                    stream_read_fn: None,
                    stream_drop_readable_fn: None,
                    future_drop_readable_fn: None,
                };
                if let Some((receiver, message)) = crate::ast::message_shape(func) {
                    self.commands.insert((receiver, message), info.clone());
                    self.compiled_user_funcs.push((idx, type_idx, func.clone()));
                    idx += 1;
                    continue;
                }
                if is_self_ctor(func) {
                    // Constructor families: several `Self`-renamed bodies
                    // share the `(Type, "Self")` primary key. The zero-arg
                    // member owns it (it's what a bare `Type()` call
                    // dispatches through); parameterized members are
                    // reached via the per-param commutative keys below,
                    // so they only fill the primary slot when nothing
                    // else has.
                    if func.params.is_empty() {
                        self.func_table.insert(key, info.clone());
                    } else {
                        self.func_table.entry(key).or_insert_with(|| info.clone());
                    }
                } else {
                    self.func_table.insert(key, info.clone());
                    // An arrow whose constructed type is declared in
                    // another file parses as a method on its first input
                    // (`Path * Source => Nums` keys on `Path`); its other
                    // inputs may pipe in too, as they do when the type is
                    // declared beside it.
                    if func.receiver.is_some() && crate::ast::is_type_name(&func.name.name) {
                        for param_name in param_component_names(func) {
                            self.func_table
                                .entry((Some(param_name), func.name.name.clone()))
                                .or_insert_with(|| info.clone());
                        }
                    }
                }

                // Self-ctor commutative registration (mirrors the extern
                // block above). After `resolve_new_syntax`, a function
                // declared as `Name = (P) -> R<Name, E>` is rewritten to
                // `Self = (P) -> ...` with receiver `Name`. We also need
                // to make it reachable from `p.Name()` — the natural
                // method-call form on a value of type `P` — by adding
                // an alias entry under `(Some(P), Name)`. Without this,
                // body-defined validating constructors (`Json = (String)
                // -> Result<Json, MalformedJson> { … }`) fall through
                // to the type-newtype constructor path in
                // `compile_constructor`, silently dropping the body.
                // Every param component registers (not just the first):
                // commutative calling lets any component be the
                // receiver. For a constructor family the members are
                // told apart by their *first* input (the checker guards
                // that no two share one), and the canonical call pipes
                // that input, so a member owns its first component's key
                // outright and only fills the others when nothing else
                // has — `Url -> Fetched` finds `Url => Fetched` even
                // though `Body * … * Url => Fetched` names `Url` too.
                if is_self_ctor(func) {
                    let recv_name = func
                        .receiver
                        .as_ref()
                        .map(|r| r.name.clone())
                        .unwrap_or_default();
                    let components = param_component_names(func);
                    for (i, param_name) in components.into_iter().enumerate() {
                        let commutative_key = (Some(param_name), recv_name.clone());
                        if i == 0 {
                            self.func_table.insert(commutative_key, info.clone());
                        } else {
                            self.func_table
                                .entry(commutative_key)
                                .or_insert_with(|| info.clone());
                        }
                    }
                }
                self.compiled_user_funcs.push((idx, type_idx, func.clone()));
                idx += 1;
            }
        }
    }

    // ── Type system ───────────────────────────────────────────────────────────

    fn get_or_add_wasm_type(&mut self, params: &[ValType], results: &[ValType]) -> u32 {
        let key = (params.to_vec(), results.to_vec());
        if let Some(&idx) = self.user_type_map.get(&key) {
            return idx;
        }
        let idx = TY_USER_START + self.user_type_sigs.len() as u32;
        self.user_type_sigs
            .push((params.to_vec(), results.to_vec()));
        self.user_type_map.insert(key, idx);
        idx
    }
}

// ── Validation ─────────────────────────────────────────────────────────────────
pub(super) fn validate(bytes: &[u8]) {
    use wasmparser::{Parser, Validator, WasmFeatures};
    let mut v = Validator::new_with_features(WasmFeatures::all());
    for payload in Parser::new(0).parse_all(bytes) {
        let p = match payload {
            Ok(p) => p,
            Err(e) => {
                eprintln!("internal error: generated invalid wasm (parse): {e}");
                std::process::exit(1);
            }
        };
        if let Err(e) = v.payload(&p) {
            eprintln!("internal error: generated invalid wasm (validate): {e}");
            std::process::exit(1);
        }
    }
}

/// The type names of a function's input components, in declaration
/// (alphabetical) order — flattening a product input and counting a
/// `T^N` repetition once, mirroring how the commutative func-table keys
/// are registered.
fn param_component_names(func: &crate::ast::FunctionDef) -> Vec<String> {
    let mut components: Vec<String> = Vec::new();
    for param in &func.params {
        match &param.ty {
            TypeExpr::Named { name, .. } => components.push(name.clone()),
            TypeExpr::Product { fields, .. } => {
                for field in fields {
                    if let TypeExpr::Named { name, .. } = field {
                        components.push(name.clone());
                    }
                }
            }
            TypeExpr::Repeat { ty, .. } => {
                if let TypeExpr::Named { name, .. } = ty.as_ref() {
                    components.push(name.clone());
                }
            }
            _ => {}
        }
    }
    components
}

/// Emits the raw core WASM module — what `component::wrap_cli` wraps.
fn generate_core_module(module: &OModule) -> Vec<u8> {
    WasmGen::new(module).compile()
}

/// Returns whether the program has a free function returning `Response`
/// (or `Result<Response, _>`), per the entry-point rule
/// (docs/src/spec/passages.md). When true, codegen routes through
/// `compile_http` and the `wasi:http/service` world.
fn has_http_entry(module: &OModule) -> bool {
    use crate::ast::{entry_world_of, EntryWorld};
    module.items.iter().any(|item| match item {
        Item::Function(func) => {
            func.receiver.is_none() && entry_world_of(&func.return_ty) == Some(EntryWorld::Http)
        }
        _ => false,
    })
}

/// The bindings codegen lowers, by WIT path: every extern whose inputs
/// it can pass and whose result it can read back.
pub fn lowered_externs(module: &OModule) -> Vec<String> {
    collect_extern_imports(module)
        .0
        .into_iter()
        .map(|ext| ext.full_path)
        .collect()
}

/// Builds the final Component Model component (`.wasm` bytes).
///
/// The output is a WASI Preview 3 component that exports
/// `wasi:cli/run@0.3.3`, imports `wasi:cli/stdout@0.3.3`,
/// and additionally imports every interface referenced by an `extern Wasm`
/// declaration in the user program.
/// It is validated with `wasmparser` before being returned.
pub fn generate(module: &OModule) -> Vec<u8> {
    // A generic function is a schema: only its instantiations are code.
    let module = &OModule {
        imports: Vec::new(),
        items: module
            .items
            .iter()
            .filter(|item| !matches!(item, Item::Function(f) if !f.generic_params.is_empty()))
            .cloned()
            .collect(),
        span: module.span,
        wit: module.wit.clone(),
    };
    // Function-typed inputs are specialized away: codegen never sees one.
    let module = &crate::specialize::lambdas(module);
    // Branch on the entry-point's world (see the entry-point rule,
    // docs/src/spec/passages.md): a CLI entry implements the world
    // synthesized from its imports, an HTTP entry that world over
    // `wasi:http/service`; `wit-component` wraps both.
    //
    // The checker has already validated which entry shape applies;
    // this dispatch is the authoritative entry-world router.
    if has_http_entry(module) {
        let bytes = component::wrap(module, &generate_http_core_module(module));
        validate(&bytes);
        return bytes;
    }

    // Web-app entries (the `init`/`update`/`view` triple) emit a raw
    // core module — the JS host is the wrapper. See the web target, docs/src/reference/web-target.md.
    if crate::ast::find_web_entry(&module.items).is_some() {
        let bytes = tail::calls(&generate_web_core_module(module));
        validate(&bytes);
        return bytes;
    }

    let core = generate_core_module(module);
    let bytes = component::wrap(module, &core);
    validate(&bytes);
    bytes
}

/// Builds a library's component: the constructors among `module`'s
/// items from `roots` on that have a WIT shape, exported as the
/// interface `canon:<package>/<package>`, and the ones left out, each
/// with why. `Err` when there is no component to build.
pub fn generate_library(
    module: &OModule,
    roots: usize,
    package: &str,
) -> Result<(Vec<u8>, Vec<String>), String> {
    // What the laws of a file ask for stays inside.
    let found = |f: &FunctionDef| {
        let inputs = f.params.iter().filter_map(|p| named_type_name(&p.ty));
        let names = inputs.chain(f.receiver.iter().map(|r| r.name.clone()));
        let mut names = names.chain([f.name.name.clone()]);
        names.any(|name| name.starts_with(crate::loader::FOUND))
    };
    let root_funcs: Vec<FunctionDef> = module.items[roots..]
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) if !found(f) => Some(f.clone()),
            _ => None,
        })
        .collect();
    let module = &OModule {
        imports: Vec::new(),
        items: module
            .items
            .iter()
            .filter(|item| !matches!(item, Item::Function(f) if !f.generic_params.is_empty()))
            .cloned()
            .collect(),
        span: module.span,
        wit: module.wit.clone(),
    };
    let module = &crate::specialize::lambdas(module);
    // Planned twice: over every root to choose the exports, then over
    // only what they reach, which is all the component compiles.
    let probe = WasmGen::probe(module);
    let signature = |f: &FunctionDef| (probe.func_wasm_params(f), probe.func_wasm_results(f));
    let chosen = library::Plan::new(
        module,
        package,
        &root_funcs,
        component::world_imports(module),
        &signature,
        &mut decode::Decoders::default(),
    )?;
    let exported = chosen.exported();
    let roots: Vec<Item> = exported.iter().cloned().map(Item::Function).collect();
    let module = &crate::checker::prune_to_reached(module, &roots);
    let mut gen = WasmGen::new_library(module, package, &exported)?;
    let core = gen.compile();
    let plan = gen.library.take().expect("a library build");
    let bytes = component::encode(&plan.resolve, plan.world, &core);
    validate(&bytes);
    Ok((bytes, chosen.skipped))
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
        .filter(|(_, p)| p.name.namespace == "canon" && p.name.name != "program")
        .map(|(id, _)| id)
        .collect();
    let mut printer = wit_component::WitPrinter::default();
    printer
        .print(resolve, decoded.package(), &own)
        .expect("print the component's world");
    printer.output.to_string()
}
