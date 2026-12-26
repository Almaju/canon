//! `extern Wasm` import collection and canonical-ABI lowering.
//!
//! Walks the module for extern declarations, parses their paths, derives
//! core WASM signatures from the program's WIT,
//! and classifies indirect-return shapes. The resolved [`ExternImport`]
//! list feeds both codegen and the program's world.
use super::*;

/// Splits an `extern Wasm` path of the form
/// `"namespace:package/interface@version#fn-name"` into
/// `(namespace, fn_name)`.
///
///   - `component_namespace` keeps the `@version` suffix; it is the name
///     wasmtime matches against the linker.
///   - `fn_name` is everything after `#`.
pub(super) fn parse_extern_path(path: &str) -> Option<(String, String)> {
    let (iface, fn_name) = path.split_once('#')?;
    Some((iface.to_string(), fn_name.to_string()))
}

/// What the canonical ABI's async lower passes flat.
const MAX_FLAT_ASYNC_PARAMS: usize = 4;

pub(super) fn collect_extern_imports(ast: &OModule) -> (Vec<ExternImport>, decode::Decoders) {
    let type_defs = build_type_defs_map(ast);
    let resolve = component::program_resolve(ast);
    let sizes = decode::sizes(resolve);
    let mut decoders = decode::Decoders::default();
    let mut raw: Vec<ExternImport> = Vec::new();
    for item in ast.items.iter() {
        let Item::Function(func) = item else { continue };
        let Some(ext) = &func.extern_wasm else {
            continue;
        };
        let Some((component_ns, fn_name)) = parse_extern_path(&ext.path) else {
            continue;
        };
        let func = &in_wit_order(func, resolve, &type_defs);
        // Each input must pass as its WIT parameter is laid out; one
        // that doesn't leaves the binding unlowered (a checker error).
        // A fused binding's inputs are its own.
        // A list whose elements don't sit in Canon's slots is written
        // out by an encoder.
        let wit = component::wit_func(resolve, &ext.path);
        let mut encoders: Vec<Option<u32>> = Vec::new();
        if let Some(wit) = wit.filter(|_| !component::extern_is_fused(&ext.path)) {
            let inputs: Vec<_> = func
                .params
                .iter()
                .filter(|p| !resolves_to_unit(&p.ty, &type_defs))
                .collect();
            let passes = inputs.len() == wit.params.len()
                && inputs.iter().zip(&wit.params).all(|(p, w)| {
                    decode::passes_as_written(resolve, &sizes, &type_defs, &w.ty, &p.ty)
                });
            if !passes {
                continue;
            }
            encoders = inputs
                .iter()
                .zip(&wit.params)
                .map(|(p, w)| decoders.param(resolve, &sizes, &type_defs, &w.ty, &p.ty))
                .collect();
        }
        // Validate the signature: flat-scalar or string params + (flat-scalar
        // OR string) return. Anything more exotic (lists, records, Result,
        // futures) is silently skipped — those externs won't appear in the
        // method table, so call sites fall through to built-in dispatch.
        let Some(component_params) = build_extern_component_params(func, &type_defs) else {
            continue;
        };
        let mut params = func_wasm_params_for(func, &type_defs);
        let mut results = func_wasm_results_for(func, &type_defs);
        let mut param_lowering: Vec<ParamLowering> = Vec::new();
        let mut narrow_result_signed: Option<bool> = None;

        // WIT-informed lowering: the WIT is the source of truth for
        // integer widths and signedness — Canon's single `Int` erases
        // both. Narrow widths (u8..u32, s8..s32) lower to core i32;
        // `emit_func_table_call` inserts the i64↔i32 conversions at
        // call sites.
        if let Some((wit_params, wit_result)) = component::extern_prim_sig(resolve, &ext.path) {
            let mut flat = 0usize;
            for (i, kind) in component_params.iter().enumerate() {
                let slots = match kind {
                    ParamKind::Scalar => 1,
                    ParamKind::String => 2,
                };
                let mut lowering = match encoders.get(i) {
                    Some(Some(n)) => ParamLowering::Encoded(*n),
                    _ => ParamLowering::AsWritten,
                };
                if let (ParamKind::Scalar, Some(Some(prim))) = (kind, wit_params.get(i)) {
                    if is_narrow_prim(*prim) && flat < params.len() && params[flat] == ValType::I64
                    {
                        params[flat] = ValType::I32;
                        lowering = ParamLowering::Narrowed;
                    }
                }
                param_lowering.push(lowering);
                flat += slots;
            }
            if let Some(Some(prim)) = wit_result {
                if results.len() == 1 && is_narrow_prim(prim) && results[0] == ValType::I64 {
                    results[0] = ValType::I32;
                    use wasm_encoder::PrimitiveValType as P;
                    narrow_result_signed = Some(matches!(prim, P::S8 | P::S16 | P::S32));
                }
            }
        }

        // A result that doesn't flatten to one core value comes back
        // through a return area, which a decoder reads into Canon's
        // layout; the fused round trips and the byte streams below
        // read theirs themselves.
        let wit_result = component::wit_func(resolve, &ext.path).and_then(|f| f.result);
        let mut indirect_return = match wit_result {
            Some(wit) if !decode::flattens_to_one(resolve, &wit) => {
                let size = sizes.size(&wit).size_wasm32() as u32;
                let decoder = decoders.root(resolve, &sizes, &type_defs, &wit, &func.return_ty);
                match decoder {
                    Some(decoder) => Some(IndirectReturnShape::Decoded { decoder, size }),
                    // No decoder reads it: unlowered, unless a fused
                    // sequence or the byte-stream drain below takes it.
                    None if component::extern_is_fused(&ext.path)
                        || component::extern_returns_byte_stream(resolve, &ext.path) =>
                    {
                        None
                    }
                    None => continue,
                }
            }
            _ => None,
        };
        // A byte stream hides behind a fallible value: the Canon
        // signature says `Result<Stdin, IoError>` with `Stdin =
        // Stream<String>`, the WIT says `tuple<stream<u8>,
        // future<result<_, error-code>>>`; the fused round trips
        // spell their result as strings.
        if let Some((ok_name, err_name)) = fallible_return_names(&func.return_ty, &type_defs) {
            // The fused round trips first: their WIT also carries a
            // stream, which the byte-stream probe would claim.
            indirect_return = if ext.path == component::WASI_HTTP_CLIENT_SEND {
                Some(IndirectReturnShape::HttpSend { ok_name, err_name })
            } else if ext.path == component::WASI_FS_READ {
                Some(IndirectReturnShape::FileRead { ok_name, err_name })
            } else if ext.path == component::WASI_FS_WRITE {
                Some(IndirectReturnShape::FileWrite { ok_name, err_name })
            } else if ext.path == component::WASI_FS_LIST {
                Some(IndirectReturnShape::FolderList { ok_name, err_name })
            } else if ext.path == component::WASI_TCP_CONNECT {
                Some(IndirectReturnShape::TcpConnect { ok_name, err_name })
            } else if ext.path == component::WASI_TCP_SEND {
                Some(IndirectReturnShape::TcpSend { ok_name, err_name })
            } else if ext.path == component::WASI_TCP_RECEIVE {
                Some(IndirectReturnShape::TcpReceive { ok_name, err_name })
            } else if ext.path == component::WASI_CLI_STDOUT_WRITE
                && func
                    .params
                    .iter()
                    .any(|p| resolves_to_stream(&p.ty, &type_defs))
            {
                Some(IndirectReturnShape::StreamWrite { ok_name, err_name })
            } else if component::extern_returns_byte_stream(resolve, &ext.path) {
                Some(IndirectReturnShape::ByteStream { ok_name, err_name })
            } else {
                indirect_return
            };
        }
        // Bare `result` (no ok/err payloads): a *direct* return — the
        // canonical ABI flattens it to a single i32 discriminant, so the
        // core signature needs no ret-area transformation. Only the
        // component-level type (`result<_, _>`) and the call-site decode
        // (flip the discriminant into a Canon `Result` struct) differ
        // from a plain scalar.
        let bare_result =
            indirect_return.is_none() && is_bare_result_return(&func.return_ty, &type_defs);
        if bare_result {
            results = vec![ValType::I32];
        }
        match (&indirect_return, results.len()) {
            (None, 0) | (None, 1) => {}
            // `(i32 reader) -> i32 future`: the flat shape the WIT gives
            // `write-via-stream`, which is what the Canon spelling
            // (`Stream<String> => Result<Printed, IoError>`) lowers to.
            (Some(IndirectReturnShape::StreamWrite { .. }), _) => {}
            (Some(_), _) => {
                // Apply the indirect-return transformation: clear results and
                // append an `i32` return-area pointer to the params.
                results.clear();
                params.push(ValType::I32);
            }
            _ => continue, // unsupported shape
        }

        // For `extern Wasm.async`, the canonical-ABI "async lower" produces
        // a core signature of:
        //   `(flat_params …, ret_ptr?) -> i32`
        // where `ret_ptr` is appended only when the WIT-level function
        // declares a result, and the trailing `i32` is the subtask status.
        // The validator (`wasmparser/src/validator/component_types.rs`
        // — the `(Abi::Lower, Concurrency::Async)` arm) drives this.
        //
        // Implementation: take the natural flat params we already
        // computed, undo any *sync* indirect-return push (the async lower
        // adds its own ret-ptr), then append one i32 ret-ptr if a result
        // is present, and set results to the single i32 status word.
        let mut spilled = 0;
        if ext.is_async {
            // Recompute flat params from scratch so we don't carry over a
            // sync indirect-return pointer added by the block above.
            let mut flat_params = func_wasm_params_for(func, &type_defs);
            // `func_wasm_results_for` is what would be emitted at the
            // WIT level (via `extern_result_to_component`); if non-empty,
            // the async lower appends a single i32 ret-ptr to params.
            let has_result =
                !func_wasm_results_for(func, &type_defs).is_empty() || indirect_return.is_some();
            // More than four go through memory, words one after the other.
            if flat_params.len() > MAX_FLAT_ASYNC_PARAMS {
                if flat_params.iter().any(|p| *p != ValType::I32) {
                    continue;
                }
                spilled = flat_params.len() as u32;
                flat_params = vec![ValType::I32];
            }
            if has_result {
                flat_params.push(ValType::I32);
            }
            params = flat_params;
            results = vec![ValType::I32];
        }

        // A fused sequence calls its own import with the core signature
        // the WIT gives it, not the one the Canon spelling implies:
        // `send` is the async lower of `(request) -> result<…>`, the
        // file streams are `descriptor` methods taking an offset.
        let mut is_async = ext.is_async;
        match indirect_return {
            Some(IndirectReturnShape::HttpSend { .. }) => {
                params = vec![ValType::I32, ValType::I32];
                results = vec![ValType::I32];
                is_async = true;
            }
            Some(IndirectReturnShape::FileRead { .. }) => {
                params = vec![ValType::I32, ValType::I64, ValType::I32];
                results = vec![];
            }
            Some(IndirectReturnShape::FileWrite { .. }) => {
                params = vec![ValType::I32, ValType::I32, ValType::I64];
                results = vec![ValType::I32];
            }
            // `connect` is the async lower of `(self, ip-socket-address)
            // -> result<_, error-code>`: its params travel through memory.
            Some(IndirectReturnShape::TcpConnect { .. }) => {
                params = vec![ValType::I32, ValType::I32];
                results = vec![ValType::I32];
                is_async = true;
            }
            Some(IndirectReturnShape::TcpSend { .. }) => {
                params = vec![ValType::I32, ValType::I32];
                results = vec![ValType::I32];
            }
            Some(
                IndirectReturnShape::FolderList { .. } | IndirectReturnShape::TcpReceive { .. },
            ) => {
                params = vec![ValType::I32, ValType::I32];
                results = vec![];
            }
            _ => {}
        }
        raw.push(ExternImport {
            full_path: ext.path.clone(),
            component_namespace: component_ns,
            fn_name,
            params,
            results,
            param_lowering,
            narrow_result_signed,
            indirect_return,
            bare_result,
            is_async,
            spilled,
            func_idx: 0, // filled in below after sorting
            stream_read_fn: None,
            stream_drop_readable_fn: None,
            future_drop_readable_fn: None,
        });
    }
    raw.sort_by(|a, b| {
        a.component_namespace
            .cmp(&b.component_namespace)
            .then(a.fn_name.cmp(&b.fn_name))
    });
    number_externs(&mut raw, FIRST_EXTERN_IMPORT_FN);
    (raw, decoders)
}

/// Gives each extern the function indices its imports take, from `next`
/// on.
pub(super) fn number_externs(externs: &mut [ExternImport], mut next: u32) {
    for e in externs {
        // `write-via-stream` is already imported for `Print`.
        if matches!(
            e.indirect_return,
            Some(IndirectReturnShape::StreamWrite { .. })
        ) {
            e.func_idx = FN_STDOUT_WRITE_VIA_STREAM;
            continue;
        }
        e.func_idx = next;
        next += 1;
        if matches!(
            e.indirect_return,
            Some(IndirectReturnShape::ByteStream { .. })
        ) {
            e.stream_read_fn = Some(next);
            e.stream_drop_readable_fn = Some(next + 1);
            e.future_drop_readable_fn = Some(next + 2);
        }
        next += e.import_slots() - 1;
    }
}

impl ExternImport {
    pub(super) fn import_slots(&self) -> u32 {
        match &self.indirect_return {
            Some(IndirectReturnShape::ByteStream { .. }) => 4,
            Some(IndirectReturnShape::StreamWrite { .. }) => 0,
            Some(shape) => 1 + fused_imports(shape).len() as u32,
            None => 1,
        }
    }
}

/// One import a fused sequence calls: its core module, its name, and
/// the core signature `wit-component` expects for it.
#[derive(Clone, Copy)]
pub(super) struct FusedImport {
    pub(super) module: &'static str,
    pub(super) name: &'static str,
    pub(super) params: &'static [ValType],
    pub(super) results: &'static [ValType],
}

const fn fused(
    module: &'static str,
    name: &'static str,
    params: &'static [ValType],
    results: &'static [ValType],
) -> FusedImport {
    FusedImport {
        module,
        name,
        params,
        results,
    }
}

/// The imports a fused sequence calls, in the order they follow the
/// extern's own import in the import section; the `*Import` enums name
/// each one's offset. Empty for a shape that fuses nothing.
pub(super) fn fused_imports(shape: &IndirectReturnShape) -> &'static [FusedImport] {
    match shape {
        IndirectReturnShape::HttpSend { .. } => HTTP_SEND_IMPORTS,
        IndirectReturnShape::FileRead { .. } => FILE_READ_IMPORTS,
        IndirectReturnShape::FileWrite { .. } => FILE_WRITE_IMPORTS,
        IndirectReturnShape::FolderList { .. } => FOLDER_LIST_IMPORTS,
        IndirectReturnShape::TcpConnect { .. } => TCP_CONNECT_IMPORTS,
        IndirectReturnShape::TcpSend { .. } => TCP_SEND_IMPORTS,
        IndirectReturnShape::TcpReceive { .. } => TCP_RECEIVE_IMPORTS,
        _ => &[],
    }
}

const HTTP_TYPES: &str = component::WASI_HTTP_TYPES_MODULE;
const FS_TYPES: &str = component::WASI_FS_TYPES_MODULE;
const FS_PREOPENS: &str = component::WASI_FS_PREOPENS_MODULE;
const I32X1: &[ValType] = &[ValType::I32];
const I32X2: &[ValType] = &[ValType::I32; 2];
const I32X3: &[ValType] = &[ValType::I32; 3];
const I64X1: &[ValType] = &[ValType::I64];

const HTTP_SEND_IMPORTS: &[FusedImport] = &[
    fused(HTTP_TYPES, "[constructor]fields", &[], I32X1),
    fused(HTTP_TYPES, "[method]fields.append", &[ValType::I32; 6], &[]),
    fused(HTTP_TYPES, "[static]request.new", &[ValType::I32; 7], &[]),
    fused(HTTP_TYPES, "[stream-new-0][static]request.new", &[], I64X1),
    fused(
        HTTP_TYPES,
        "[stream-write-0][static]request.new",
        I32X3,
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[stream-drop-writable-0][static]request.new",
        I32X1,
        &[],
    ),
    fused(HTTP_TYPES, "[future-new-1][static]request.new", &[], I64X1),
    fused(
        HTTP_TYPES,
        "[future-write-1][static]request.new",
        I32X2,
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[future-drop-writable-1][static]request.new",
        I32X1,
        &[],
    ),
    fused(
        HTTP_TYPES,
        "[future-drop-readable-2][static]request.new",
        I32X1,
        &[],
    ),
    fused(
        HTTP_TYPES,
        "[method]request.set-method",
        &[ValType::I32; 4],
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[method]request.set-scheme",
        &[ValType::I32; 5],
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[method]request.set-authority",
        &[ValType::I32; 4],
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[method]request.set-path-with-query",
        &[ValType::I32; 4],
        I32X1,
    ),
    fused(HTTP_TYPES, "[method]response.get-status-code", I32X1, I32X1),
    fused(HTTP_TYPES, "[static]response.consume-body", I32X3, &[]),
    fused(
        HTTP_TYPES,
        "[future-new-0][static]response.consume-body",
        &[],
        I64X1,
    ),
    fused(
        HTTP_TYPES,
        "[future-write-0][static]response.consume-body",
        I32X2,
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[future-drop-writable-0][static]response.consume-body",
        I32X1,
        &[],
    ),
    fused(
        HTTP_TYPES,
        "[stream-read-1][static]response.consume-body",
        I32X3,
        I32X1,
    ),
    fused(
        HTTP_TYPES,
        "[stream-drop-readable-1][static]response.consume-body",
        I32X1,
        &[],
    ),
    fused(
        HTTP_TYPES,
        "[future-drop-readable-2][static]response.consume-body",
        I32X1,
        &[],
    ),
];

/// Opening a file is shared by both file sequences: the preopened
/// root, then the async `open-at` (its six flat params travel through
/// memory), then the descriptor is dropped again.
const FILE_OPEN_IMPORTS: [FusedImport; 3] = [
    fused(FS_PREOPENS, "get-directories", I32X1, &[]),
    fused(
        FS_TYPES,
        "[async-lower][method]descriptor.open-at",
        I32X2,
        I32X1,
    ),
    fused(FS_TYPES, "[resource-drop]descriptor", I32X1, &[]),
];

const FILE_READ_IMPORTS: &[FusedImport] = &[
    FILE_OPEN_IMPORTS[0],
    FILE_OPEN_IMPORTS[1],
    FILE_OPEN_IMPORTS[2],
    fused(
        FS_TYPES,
        "[stream-read-0][method]descriptor.read-via-stream",
        I32X3,
        I32X1,
    ),
    fused(
        FS_TYPES,
        "[stream-drop-readable-0][method]descriptor.read-via-stream",
        I32X1,
        &[],
    ),
    fused(
        FS_TYPES,
        "[future-drop-readable-1][method]descriptor.read-via-stream",
        I32X1,
        &[],
    ),
];

const FILE_WRITE_IMPORTS: &[FusedImport] = &[
    FILE_OPEN_IMPORTS[0],
    FILE_OPEN_IMPORTS[1],
    FILE_OPEN_IMPORTS[2],
    fused(
        FS_TYPES,
        "[stream-new-0][method]descriptor.write-via-stream",
        &[],
        I64X1,
    ),
    fused(
        FS_TYPES,
        "[stream-write-0][method]descriptor.write-via-stream",
        I32X3,
        I32X1,
    ),
    fused(
        FS_TYPES,
        "[stream-drop-writable-0][method]descriptor.write-via-stream",
        I32X1,
        &[],
    ),
    fused(
        FS_TYPES,
        "[future-read-1][method]descriptor.write-via-stream",
        I32X2,
        I32X1,
    ),
    fused(
        FS_TYPES,
        "[future-drop-readable-1][method]descriptor.write-via-stream",
        I32X1,
        &[],
    ),
];

/// `FILE_READ_IMPORTS`'s shape over `read-directory`: its stream
/// carries `directory-entry` records instead of bytes.
const FOLDER_LIST_IMPORTS: &[FusedImport] = &[
    FILE_OPEN_IMPORTS[0],
    FILE_OPEN_IMPORTS[1],
    FILE_OPEN_IMPORTS[2],
    fused(
        FS_TYPES,
        "[stream-read-0][method]descriptor.read-directory",
        I32X3,
        I32X1,
    ),
    fused(
        FS_TYPES,
        "[stream-drop-readable-0][method]descriptor.read-directory",
        I32X1,
        &[],
    ),
    fused(
        FS_TYPES,
        "[future-drop-readable-1][method]descriptor.read-directory",
        I32X1,
        &[],
    ),
];

const SOCKETS: &str = component::WASI_SOCKETS_TYPES_MODULE;

/// `connect`'s fused imports, after its own: the socket it connects,
/// and the lookup of the host's addresses.
const TCP_CONNECT_IMPORTS: &[FusedImport] = &[
    fused(SOCKETS, "[static]tcp-socket.create", I32X2, &[]),
    fused(
        component::WASI_SOCKETS_LOOKUP_MODULE,
        "[async-lower]resolve-addresses",
        I32X3,
        I32X1,
    ),
];

/// `send`'s, after its own: the byte stream it is handed, and its writes.
const TCP_SEND_IMPORTS: &[FusedImport] = &[
    fused(SOCKETS, "[stream-new-0][method]tcp-socket.send", &[], I64X1),
    fused(
        SOCKETS,
        "[stream-write-0][method]tcp-socket.send",
        I32X3,
        I32X1,
    ),
];

/// `receive`'s, after its own: reads of the byte stream it hands back.
const TCP_RECEIVE_IMPORTS: &[FusedImport] = &[fused(
    SOCKETS,
    "[stream-read-0][method]tcp-socket.receive",
    I32X3,
    I32X1,
)];

/// Offsets into `FILE_READ_IMPORTS` / `FILE_WRITE_IMPORTS` /
/// `FOLDER_LIST_IMPORTS` (the first three are shared, and the read
/// and the listing share the rest), from the extern's own index + 1.
#[derive(Clone, Copy)]
pub(super) enum FileImport {
    GetDirectories = 0,
    OpenAt,
    DescriptorDrop,
    // read
    BodyRead,
    BodyDropReadable,
    BodyTrailersDropReadable,
}

#[derive(Clone, Copy)]
pub(super) enum FileWriteImport {
    ContentsNew = 3,
    ContentsWrite,
    ContentsDropWritable,
    DoneRead,
    DoneDropReadable,
}

/// Offsets into `HTTP_SEND_IMPORTS`, from the `send` import's index + 1.
#[derive(Clone, Copy)]
pub(super) enum HttpSendImport {
    FieldsNew = 0,
    FieldsAppend,
    RequestNew,
    ContentsNew,
    ContentsWrite,
    ContentsDropWritable,
    TrailersNew,
    TrailersWrite,
    TrailersDropWritable,
    TransmitDropReadable,
    SetMethod,
    SetScheme,
    SetAuthority,
    SetPathWithQuery,
    GetStatusCode,
    ConsumeBody,
    ResFutureNew,
    ResFutureWrite,
    ResFutureDropWritable,
    BodyRead,
    BodyDropReadable,
    BodyTrailersDropReadable,
}

/// A type's spelling with each name's module qualifier dropped
/// (`List<sqlite.spin.sqlite.sqlite.Value>` is `List<Value>`): a name a
/// dependency's binding shares with another module is spelled
/// qualified (`qualify_names`), its WIT spelling bare.
fn unqualified(spelling: &str) -> String {
    let mut out = String::new();
    let mut name = String::new();
    for c in spelling.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
            name.push(c);
            continue;
        }
        out.push_str(name.rsplit('.').next().unwrap_or(""));
        name.clear();
        out.push(c);
    }
    out.pop();
    out
}

/// An extern with its inputs in the order its WIT function takes them.
/// A binding's inputs are written alphabetically, like every product,
/// and a call binds them by type; the core call passes them in the
/// WIT's order. Each input is matched to the parameter its type
/// spells; a capability marker (`Unit`, no core value) stays first, and
/// inputs that don't match one-to-one stay as written.
pub(super) fn in_wit_order(
    func: &FunctionDef,
    resolve: &wit_parser::Resolve,
    type_defs: &HashMap<String, TypeExpr>,
) -> FunctionDef {
    let mut ordered = func.clone();
    let Some(wit) = func
        .extern_wasm
        .as_ref()
        .and_then(|ext| component::wit_func(resolve, &ext.path))
    else {
        return ordered;
    };
    let (mut params, mut rest): (Vec<_>, Vec<_>) = func
        .params
        .iter()
        .cloned()
        .partition(|p| resolves_to_unit(&p.ty, type_defs));
    for p in &wit.params {
        let Ok(written) = crate::bindgen::render_type(resolve, &p.ty) else {
            return ordered;
        };
        let written = crate::syntax::printer::line(&written);
        let Some(i) = rest.iter().position(|q| {
            let given = unqualified(&crate::ast::type_expr_canonical(&q.ty));
            crate::syntax::quoted(&given) == written
        }) else {
            return ordered;
        };
        params.push(rest.remove(i));
    }
    if rest.is_empty() {
        ordered.params = params;
    }
    ordered
}

/// True if `func` is a Self-renamed constructor (parsed from
/// `Name = (…) -> Name` and normalised by `resolve_new_syntax`). For these,
/// the receiver is the *type* being constructed rather than a real parameter
/// — it doesn't appear in the WASM signature or at call sites.
pub(super) fn is_self_ctor(func: &FunctionDef) -> bool {
    func.name.name == "Self" && func.receiver.is_some()
}

/// Computes the WASM parameter types for a function. The receiver counts as
/// a runtime parameter *except* for `Self`-renamed constructors, where it's
/// purely a type-level marker.
pub(super) fn func_wasm_params_for(
    func: &FunctionDef,
    type_defs: &HashMap<String, TypeExpr>,
) -> Vec<ValType> {
    let mut out = Vec::new();
    if let Some(recv) = &func.receiver {
        if !is_self_ctor(func) {
            out.extend(resolve_name_val_types(&recv.name, type_defs));
        }
    }
    for p in &func.params {
        out.extend(type_expr_val_types(&p.ty, type_defs));
    }
    out
}

/// The type names of a function's input components, in parameter order:
/// one per input a call site supplies. Mirrors `func_wasm_params_for`'s
/// receiver rule, flattens a product parameter into its components, and
/// spells a `T^N` repetition as N inputs of `T`. A component whose type
/// isn't a plain name contributes nothing, which makes the list shorter
/// than the input count and so opts the callee out of by-type binding.
pub(super) fn func_input_types(func: &FunctionDef) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(recv) = &func.receiver {
        if !is_self_ctor(func) {
            out.push(recv.name.clone());
        }
    }
    for p in &func.params {
        match &p.ty {
            TypeExpr::Named { name, .. } => out.push(name.clone()),
            TypeExpr::Product { fields, .. } => {
                for field in fields {
                    if let TypeExpr::Named { name, .. } = field {
                        out.push(name.clone());
                    }
                }
            }
            TypeExpr::Repeat { ty, count, .. } => {
                if let TypeExpr::Named { name, .. } = ty.as_ref() {
                    out.extend(std::iter::repeat_n(name.clone(), *count as usize));
                }
            }
            _ => {}
        }
    }
    out
}

pub(super) fn func_wasm_results_for(
    func: &FunctionDef,
    type_defs: &HashMap<String, TypeExpr>,
) -> Vec<ValType> {
    type_expr_val_types(&func.return_ty, type_defs)
}

/// The arm names of a `Result<A, B>` return whose `A` is a string, a
/// stream or `Unit` and whose `B` is a string — the shapes the fused
/// sequences, the byte streams and the stream write produce. `None`
/// for any other return.
fn fallible_return_names(
    return_ty: &TypeExpr,
    type_defs: &HashMap<String, TypeExpr>,
) -> Option<(String, String)> {
    let TypeExpr::Named { name, generics, .. } = resolve_alias_structural(return_ty, type_defs)
    else {
        return None;
    };
    let [ok, err] = generics.as_slice() else {
        return None;
    };
    let fits = name == "Result"
        && (resolves_to_string(ok, type_defs)
            || resolves_to_stream(ok, type_defs)
            || resolves_to_unit(ok, type_defs)
            || resolves_to(ok, "Handle", type_defs))
        && resolves_to_string(err, type_defs);
    fits.then(|| (named_type_name(ok)?, named_type_name(err)?).into())
        .flatten()
}

/// True when an extern's return type is `Result<A, B>` with both arms
/// resolving (through user alias chains) to `Unit` — the shape a
/// bindgen mint takes for a WIT bare `result;` return (`Sync = Unit`
/// plus a constructor returning `Result<Sync, Unit>`).
pub(super) fn is_bare_result_return(
    return_ty: &TypeExpr,
    type_defs: &HashMap<String, TypeExpr>,
) -> bool {
    let TypeExpr::Named { name, generics, .. } = return_ty else {
        return false;
    };
    name == "Result"
        && generics.len() == 2
        && generics.iter().all(|g| resolves_to_unit(g, type_defs))
}

fn resolves_to_unit(ty: &TypeExpr, type_defs: &HashMap<String, TypeExpr>) -> bool {
    resolves_to(ty, "Unit", type_defs)
}

/// True when `ty` is a chain of plain aliases ending at `root`.
fn resolves_to(ty: &TypeExpr, root: &str, type_defs: &HashMap<String, TypeExpr>) -> bool {
    let mut cur = ty;
    for _ in 0..20 {
        let TypeExpr::Named { name, generics, .. } = cur else {
            return false;
        };
        if !generics.is_empty() {
            return false;
        }
        if name == root {
            return true;
        }
        match type_defs.get(name) {
            Some(body) => cur = body,
            None => return false,
        }
    }
    false
}

/// Resolves an extern function's parameter types (receiver-first) into a list
/// of `ParamKind`s. Returns `None` if any parameter uses a type we can't yet
/// represent at the component-model boundary (lists, records, Result,
/// futures, …).
pub(super) fn build_extern_component_params(
    func: &FunctionDef,
    type_defs: &HashMap<String, TypeExpr>,
) -> Option<Vec<ParamKind>> {
    let mut out = Vec::new();
    // Self-renamed constructors carry their target type as `receiver`, but
    // it isn't a runtime parameter — the call `Name(…)` doesn't push the
    // type, only the explicit args.
    if let Some(recv) = &func.receiver {
        if !is_self_ctor(func) {
            let vts = resolve_name_val_types(&recv.name, type_defs);
            push_param_kind(&mut out, recv.name.as_str(), &vts)?;
        }
    }
    for p in &func.params {
        let vts = type_expr_val_types(&p.ty, type_defs);
        let display = match &p.ty {
            TypeExpr::Named { name, .. } => name.as_str(),
            _ => "",
        };
        push_param_kind(&mut out, display, &vts)?;
    }
    Some(out)
}

pub(super) fn push_param_kind(
    out: &mut Vec<ParamKind>,
    _type_name: &str,
    vts: &[ValType],
) -> Option<()> {
    match vts.len() {
        // Capability marker / unit: no component-level parameter.
        0 => Some(()),
        1 => {
            out.push(ParamKind::Scalar);
            Some(())
        }
        // Any `(i32, i32)` pair lowered through `resolve_name_val_types` /
        // `type_expr_val_types` came from `String` or a `String`-aliased
        // user type (`Path`, `File`, `Url`, …). Both share the same
        // canonical-ABI representation, so accept them uniformly here.
        2 if vts == [ValType::I32, ValType::I32] => {
            out.push(ParamKind::String);
            Some(())
        }
        _ => None, // unsupported (list, record, generic, …)
    }
}

/// Component-model parameter kind for an `extern Wasm` argument.
#[derive(Clone, Debug)]
pub(super) enum ParamKind {
    /// A flat scalar.
    Scalar,
    /// A `string` parameter. Lowers to `(i32 ptr, i32 len)` at the core ABI.
    String,
}

/// Shape of an indirect (memory-based) return value. The canonical ABI uses
/// indirect return whenever the result's flat representation exceeds
/// `MAX_FLAT_RESULTS = 1`. The caller allocates a return area and passes its
/// pointer as a trailing `i32` parameter; the host writes the result there
/// and the caller decodes it after the call.
#[derive(Clone, Debug)]
pub(super) enum IndirectReturnShape {
    /// Any other result too wide for one core value: the return area
    /// holds `size` bytes, which decoder `decoder` reads (`decode`).
    Decoded { decoder: u32, size: u32 },
    /// `tuple<stream<u8>, future<result<_, error-code>>>` return — the
    /// shape `wasi:cli/stdin`'s `read-via-stream` and its filesystem
    /// and socket siblings share. Return area: 8 bytes, the readable
    /// stream handle at +0 and the completion future at +4. The decode
    /// drains the stream to its end into one contiguous string, drops
    /// both handles, and builds the same 12-byte `Result` struct
    /// `ResultStringString` does, so `?` and dispatch see an ordinary
    /// fallible string.
    ByteStream { ok_name: String, err_name: String },
    /// `wasi:http/client`'s `send`, fused: the extern takes
    /// `Authority * Body * Method * PathWithQuery * RequestHeaders *
    /// Scheme` and codegen builds the `request` resource, sends it
    /// (async), and drains the `response` into `"NNN body"` — the
    /// three status digits, a space, the body — or, for a transport
    /// failure, `"0NN message"` with the `error-code` case number. The
    /// stdlib turns that into `Result<Fetched, HttpError>` in Canon.
    /// Return area: the 32-byte `result<response, error-code>` (payload
    /// at +8: `error-code` has an `option<u64>` case).
    HttpSend { ok_name: String, err_name: String },
    /// `wasi:filesystem`'s `read-via-stream`, fused: the extern takes
    /// the path, codegen opens it under the preopened root (`open-at`,
    /// async) and drains the stream, as `ByteStream` drains. The `Err`
    /// arm is the `error-code` case number, two digits, then a space
    /// and the `other` case's message when there is one; the stdlib
    /// names the case in Canon. Return area: `open-at`'s
    /// `result<descriptor, error-code>`, 24 bytes.
    FileRead { ok_name: String, err_name: String },
    /// `wasi:filesystem`'s `write-via-stream`, fused: open with create
    /// and truncate, write the contents through a fresh stream, read
    /// the completion future. `Ok` carries the path back; `Err` is
    /// spelled as for `FileRead`.
    FileWrite { ok_name: String, err_name: String },
    /// `wasi:filesystem`'s `read-directory`, fused: the extern takes
    /// the folder's path, codegen opens it as a directory and drains
    /// the entries into one string — per entry, the `descriptor-type`
    /// case as a digit, the name, then `/` (which no name holds). The
    /// stdlib sorts that into files and folders in Canon; `Err` is
    /// spelled as for `FileRead`. Return area: `open-at`'s, 24 bytes.
    FolderList { ok_name: String, err_name: String },
    /// `wasi:cli/stdout`'s `write-via-stream`, pumped: the extern takes
    /// a `Stream<String>`, codegen makes a fresh byte stream through
    /// the stdout builtins it already imports, writes each chunk
    /// pulled into it, drops the writer, and reads the completion
    /// future. `Err` carries the `error-code` case name. Return area:
    /// the 8-byte `result<_, error-code>`.
    StreamWrite { ok_name: String, err_name: String },
    /// `wasi:sockets`' `connect`, fused with `resolve-addresses` and
    /// `create`: the extern takes a host name and a port, connects to
    /// the host's first IPv4 address and gives a socket — a 12-byte cell of the TCP handle, the
    /// writer of the stream `send` was handed (0 before the first
    /// write) and the reader `receive` handed back (0 before the first
    /// read). `Err` is the failing step's `error-code` case name.
    TcpConnect { ok_name: String, err_name: String },
    /// `send`, on a socket: the first write hands `send` a fresh byte
    /// stream, every write fills its writer until the bytes are all
    /// taken. `Err` when the peer stops reading first.
    TcpSend { ok_name: String, err_name: String },
    /// `receive`, on a socket: the first read takes the stream
    /// `receive` hands back, every read the bytes that have arrived,
    /// up to 64 KiB — the empty string once the peer has closed.
    TcpReceive { ok_name: String, err_name: String },
}

impl IndirectReturnShape {
    /// Size of the return area in bytes (must be a multiple of 4).
    pub(super) fn return_area_size(&self) -> u32 {
        match self {
            IndirectReturnShape::Decoded { size, .. } => *size,
            IndirectReturnShape::ByteStream { .. } => 8,
            IndirectReturnShape::HttpSend { .. } => 32,
            IndirectReturnShape::FileRead { .. }
            | IndirectReturnShape::FileWrite { .. }
            | IndirectReturnShape::FolderList { .. } => 24,
            IndirectReturnShape::StreamWrite { .. } => 8,
            IndirectReturnShape::TcpConnect { .. }
            | IndirectReturnShape::TcpSend { .. }
            | IndirectReturnShape::TcpReceive { .. } => 8,
        }
    }
}

/// A user `extern Wasm` declaration, resolved to the bits we need at codegen
/// and component-wrapping time.
/// How a call site turns an argument's Canon value into its WIT
/// parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ParamLowering {
    AsWritten,
    /// The WIT-informed override changed the core slot from Canon's
    /// i64 `Int` to a narrow i32: `i32.wrap_i64` it. Bool params are
    /// i32 on both sides and never narrow.
    Narrowed,
    /// A list written out by encoder `n`.
    Encoded(u32),
}

#[derive(Clone, Debug)]
pub(super) struct ExternImport {
    /// The full path string from the source program, kept verbatim for error
    /// messages and debugging.
    pub(super) full_path: String,
    /// Component-level import name, e.g.
    /// `"wasi:random/random@0.3.3"`.
    /// Multiple functions can share the same `component_namespace` — they end
    /// up as members of the same imported instance.
    pub(super) component_namespace: String,
    /// Function name within the interface, e.g. `"get-random-u64"`.
    pub(super) fn_name: String,
    /// Core WASM signature after any indirect-return transformation:
    /// `returns_string` extends `params` with an `i32` return-area pointer
    /// and clears `results`.
    pub(super) params: Vec<ValType>,
    pub(super) results: Vec<ValType>,
    /// Per-component-parameter: how the call site lowers it.
    pub(super) param_lowering: Vec<ParamLowering>,
    /// `Some(signed)` when the result slot narrowed from i64 to i32 —
    /// call sites extend back (sign- or zero-extending).
    pub(super) narrow_result_signed: Option<bool>,
    /// Indirect-return shape, if the result type doesn't fit in a single
    /// flat WASM value. `None` means the function returns a flat scalar (or
    /// nothing). `Some(shape)` means the core signature appends an `i32`
    /// return-area pointer and clears the result list.
    pub(super) indirect_return: Option<IndirectReturnShape>,
    /// True for a WIT bare `result;` return (no ok/err payloads). A
    /// *direct* return — one i32 discriminant — but the component-level
    /// type is `result<_, _>` and the call site flips the discriminant
    /// into a Canon `Result` struct (WIT: 0=ok; Canon: Err=0, Ok=1).
    pub(super) bare_result: bool,
    /// `true` for an `extern Wasm.async` declaration. The canonical-ABI
    /// lowering uses `CanonicalOption::Async`, which collapses the core
    /// signature to `(i32, i32) -> i32` regardless of the original flat
    /// shape — see the async-rewrite branch in `collect_extern_imports`.
    pub(super) is_async: bool,
    /// How many words of its inputs go through memory; 0 when they are
    /// passed flat.
    pub(super) spilled: u32,
    /// Final function index assigned inside the core module's function index
    /// space (after the stdout canonical-builtin imports but before any
    /// compiled function).
    pub(super) func_idx: u32,
    /// A `ByteStream` return drains the stream at the boundary through
    /// the canonical builtins typed for *this* function
    /// (`[stream-read-0]<fn>`, `[stream-drop-readable-0]<fn>`,
    /// `[future-drop-readable-1]<fn>`), imported right after it.
    pub(super) stream_read_fn: Option<u32>,
    pub(super) stream_drop_readable_fn: Option<u32>,
    pub(super) future_drop_readable_fn: Option<u32>,
}
