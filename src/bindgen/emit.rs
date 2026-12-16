//! Emit Canon source from a parsed `wit_parser::Resolve`.
//!
//! For each interface in the resolve, this produces one `.can` file
//! containing:
//!
//!   - Type declarations (aliases, lists, resources, etc.), emitted in
//!     alphabetical order. A record, enum, variant or flags type gets a
//!     file of its own instead, beside the interface's, declaring it
//!     with its parts.
//!   - Function declarations as `extern Wasm("ns:pkg/iface@ver#fn") name = (...) => T`,
//!     also in alphabetical order.
//!
//! Out of scope: async functions, and shapes codegen has no lowering
//! for (tuples, flags, `char`, streams and futures outside the fused
//! bindings). Such an item is reported as skipped; the rest of the
//! interface is still emitted.

use std::collections::BTreeMap;
use std::fmt::Write;

use std::collections::BTreeSet;

use wit_parser::{
    Function, FunctionKind, Handle, Interface, InterfaceId, Resolve, Type, TypeDef, TypeDefKind,
    TypeId, TypeOwner,
};

use super::naming::{
    interface_file_path, kebab_to_camel, kebab_to_pascal, kebab_to_snake, split_interface_id,
};

/// One file's worth of generated output.
pub struct EmittedFile {
    pub relative_path: String,
    pub content: String,
    /// The WIT interface URN this file was generated from, of the form
    /// `"<ns>:<pkg>/<iface>@<version>"`. Used by `canon install` to
    /// populate the install index alongside the generated source; the
    /// loader then reconstructs per-function `extern Wasm` paths from
    /// this URN plus the function name.
    pub urn: String,
    /// Items the generator skipped because their WIT shape isn't yet
    /// representable in Canon (resources, async, streams, futures, …).
    /// The caller surfaces these on stderr — the file itself is kept as
    /// clean Canon source since the language has no comments.
    pub skipped: Vec<String>,
}

pub fn emit_all(resolve: &Resolve) -> Vec<EmittedFile> {
    let mut out = Vec::new();
    // Alphabetical iteration over interfaces by their fully-qualified id.
    let mut ifaces: BTreeMap<String, (InterfaceId, &Interface)> = BTreeMap::new();
    for (id, iface) in resolve.interfaces.iter() {
        if let Some(qid) = qualified_interface_id(resolve, iface) {
            ifaces.insert(qid, (id, iface));
        }
    }
    // Batch-level collision census. Each interface is its own module,
    // so two interfaces may both mint `Now`; what they cannot share is
    // a constructor input. A function whose name appears in more than
    // one interface of this install set takes its interface's
    // capability marker as input (`MonotonicClock => Now`), so the two
    // constructors never meet on `Unit` — see `emit_function`.
    let mut fn_name_uses: BTreeMap<String, u32> = BTreeMap::new();
    for (_, iface) in ifaces.values() {
        for name in iface.functions.keys() {
            *fn_name_uses.entry(kebab_to_camel(name)).or_default() += 1;
        }
    }
    for (qualified_id, (id, iface)) in ifaces {
        out.extend(emit_interface(
            resolve,
            id,
            iface,
            &qualified_id,
            &fn_name_uses,
        ));
    }
    // A type another interface declares is imported, like any name from
    // another folder.
    let sources: Vec<(&str, &str)> = out
        .iter()
        .map(|f| (f.relative_path.as_str(), f.content.as_str()))
        .collect();
    let imports = crate::loader::binding_imports(&sources);
    for (file, lines) in out.iter_mut().zip(imports) {
        if !lines.is_empty() {
            let pairs = lines.iter().filter_map(|line| line.split_once(" <- "));
            let lines = crate::formatter::import_lines(pairs);
            file.content = format!("{}\n\n{}", lines.join("\n"), file.content);
        }
    }
    out
}

/// `wasi:clocks/monotonic-clock@0.3.3`, or `None` if the
/// interface is anonymous (inline `world` decls) — we don't emit those.
fn qualified_interface_id(resolve: &Resolve, iface: &Interface) -> Option<String> {
    let name = iface.name.as_deref()?;
    let pkg_id = iface.package?;
    let pkg = &resolve.packages[pkg_id];
    let ver = pkg
        .name
        .version
        .as_ref()
        .map(|v| format!("@{}", v))
        .unwrap_or_default();
    Some(format!(
        "{}:{}/{}{}",
        pkg.name.namespace, pkg.name.name, name, ver
    ))
}

fn emit_interface(
    resolve: &Resolve,
    self_iface_id: InterfaceId,
    iface: &Interface,
    qualified_id: &str,
    fn_name_uses: &BTreeMap<String, u32>,
) -> Vec<EmittedFile> {
    let Some((ns, pkg, iface_name, ver)) = split_interface_id(qualified_id) else {
        return Vec::new();
    };
    let relative_path = interface_file_path(&ns, &pkg, &iface_name, ver.as_deref());
    // A record, enum, variant or flags type is a module of its own,
    // declared with its parts in `<iface>/<type>/main.can`.
    let mut type_files: Vec<EmittedFile> = Vec::new();

    let mut content = String::new();
    let mut skipped: Vec<String> = Vec::new();

    // Tracks every other interface whose types we transitively reference
    // (via `use other.{foo}` in WIT, or as a field/param/return type).
    // We emit one `use <ns>/<pkg>/<iface>` per entry, alphabetical.
    let mut external_use_paths: BTreeSet<String> = BTreeSet::new();

    // Type declarations, alphabetical by their PascalCase name.
    let mut type_decls: BTreeMap<String, String> = BTreeMap::new();
    for (name, type_id) in &iface.types {
        // If the entry is just an alias to a type owned by a different
        // interface (i.e. a WIT `use other.{name}` reference), don't emit
        // a local decl — record the source interface so we emit a `use`.
        if let Some(source_iface) = external_alias_source(resolve, *type_id, self_iface_id) {
            if let Some(use_path) = interface_use_path(resolve, source_iface) {
                external_use_paths.insert(use_path);
            }
            continue;
        }

        let pascal = kebab_to_pascal(name);
        match emit_type_decl(
            resolve,
            &pascal,
            *type_id,
            &mut external_use_paths,
            self_iface_id,
        ) {
            Ok(Some((decl, false))) => {
                type_decls.insert(pascal, decl);
            }
            Ok(Some((decl, true))) => {
                let dir = relative_path.trim_end_matches("main.can");
                type_files.push(EmittedFile {
                    relative_path: format!("{dir}{}/main.can", name.to_lowercase()),
                    content: decl,
                    urn: qualified_id.to_string(),
                    skipped: Vec::new(),
                });
            }
            Ok(None) => {} // pure alias to a local type — nothing to emit
            Err(reason) => {
                skipped.push(format!("{}: type {} ({})", qualified_id, pascal, reason));
            }
        }
    }

    // Function declarations, alphabetical by the type each constructs.
    // Keyed by `(constructed-type, wit-fn-name)` so two constructors of
    // the same type (a constructor family) both survive and stay ordered.
    let fn_ctx = FnEmitCtx {
        iface_name: &iface_name,
        fn_name_uses,
    };
    let mut fn_decls: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut needs_capability = false;
    for (name, func) in &iface.functions {
        match emit_function(
            resolve,
            &fn_ctx,
            name,
            func,
            &mut external_use_paths,
            self_iface_id,
        ) {
            // Two functions of one interface minting one name
            // (`[method]a.close` and `[method]b.close`) would be one
            // module's two `Close`s: the second is reported, not renamed.
            // A constructor constructs the resource declared above.
            Ok((sort_key, _, _))
                if (type_decls.contains_key(&sort_key)
                    && !matches!(func.kind, FunctionKind::Constructor(_)))
                    || fn_decls.keys().any(|(k, _)| *k == sort_key) =>
            {
                skipped.push(format!(
                    "{qualified_id}: fn {name} (`{sort_key}` already names another declaration)"
                ));
            }
            Ok((sort_key, decl, used_capability)) => {
                needs_capability |= used_capability;
                fn_decls.insert((sort_key, name.clone()), decl);
            }
            Err(reason) => {
                skipped.push(format!("{qualified_id}: fn {name} ({reason})"));
            }
        }
    }

    // A colliding function takes an interface capability marker as
    // input (see `emit_function`); declare that marker type here. It is
    // a zero-data `Unit` capability, so the codegen drops the receiver
    // and the WIT function stays zero-arg.
    if needs_capability {
        let cap = kebab_to_pascal(&iface_name);
        type_decls.insert(cap.clone(), format!("{cap} = Unit\n"));
    }

    // Binding files carry no header: the vendored path spells the
    // interface URN, and the loader derives each declaration's binding
    // from it (a binding file is recognized by shape). Its imports are
    // written once every file of the set is emitted (`emit_all`);
    // `external_use_paths` gates which type entries are alias re-exports
    // vs. local declarations.
    for decl in type_decls.values() {
        content.push_str(decl);
        content.push('\n');
    }
    for decl in fn_decls.values() {
        content.push_str(decl);
        content.push('\n');
    }

    let mut files = vec![EmittedFile {
        relative_path,
        content,
        urn: qualified_id.to_string(),
        skipped,
    }];
    files.extend(type_files);
    files
}

/// If `type_id` is a transparent alias whose target is owned by a different
/// interface than `self_iface`, return the source interface id. WIT models
/// `use other.{name}` as a local `TypeDefKind::Type(Type::Id(target))`
/// alias where `target.owner` is the other interface.
fn external_alias_source(
    resolve: &Resolve,
    type_id: TypeId,
    self_iface: InterfaceId,
) -> Option<InterfaceId> {
    let td = &resolve.types[type_id];
    // The local alias entry itself is owned by the current interface; we
    // care about where its target lives.
    if td.owner != TypeOwner::Interface(self_iface) {
        // Not a local alias — caller should handle separately.
        return None;
    }
    if let TypeDefKind::Type(Type::Id(target)) = td.kind {
        let target_td = &resolve.types[target];
        if let TypeOwner::Interface(other) = target_td.owner {
            if other != self_iface {
                return Some(other);
            }
        }
    }
    None
}

/// Build `<ns>/<pkg>/<iface>` (without the trailing `.can`) for use in a
/// `use` directive.
fn interface_use_path(resolve: &Resolve, iface_id: InterfaceId) -> Option<String> {
    let iface = &resolve.interfaces[iface_id];
    let qualified_id = qualified_interface_id(resolve, iface)?;
    let (ns, pkg, iface_name, _ver) = split_interface_id(&qualified_id)?;
    // A WIT interface lives at `<ns>/<pkg>/<iface>` from a consumer's
    // point of view. After `canon install` writes the bindings to
    // `<project>/bindgen/<ns>/<pkg>/<iface>.can`, the loader resolves
    // `use <ns>/<pkg>/<iface>` against that file (via the project's
    // `bindgen/` lookup for user code, or via the same-package bundled
    // lookup for compiler-shipped `canon`). Before the manifest-
    // driven flow landed, bindings lived inside the `canon/wasi`
    // bundled package and this function emitted an `canon/wasi/…`
    // prefix; that prefix is gone now.
    Some(format!(
        "{}/{}/{}",
        kebab_to_snake(&ns),
        kebab_to_snake(&pkg),
        kebab_to_snake(&iface_name),
    ))
}

/// Returns `Ok(Some((decl, own_module)))` if a Canon declaration was
/// produced for this type — `own_module` when it declares parts (a
/// record's fields, an enum's or variant's cases, a flags type's flags),
/// which then live with it in a module of their own, named as WIT names
/// them — `Ok(None)` if the type is a transparent alias to another local
/// type that needs no declaration of its own, or `Err(reason)` if the
/// type uses a feature we don't yet support (resource, future, stream).
fn emit_type_decl(
    resolve: &Resolve,
    name: &str,
    type_id: TypeId,
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<Option<(String, bool)>, String> {
    let td: &TypeDef = &resolve.types[type_id];
    match &td.kind {
        TypeDefKind::Record(record) => {
            // Product type. Each field becomes its own newtype, named as
            // WIT names it (record `point` with fields `x`/`y` → `Point =
            // X * Y` + `X = Float` + `Y = Float`), which satisfies Canon's
            // "product members are distinct types" rule even when several
            // fields share a WIT type. A field named after its own type is
            // that type.
            let mut fields: Vec<(String, String)> = Vec::new();
            for f in &record.fields {
                let fname = kebab_to_pascal(&f.name);
                let fty = render_type(resolve, &f.ty, external_use_paths, self_iface)?;
                fields.push((fname, fty));
            }
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            let rhs = fields
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(" * ");
            let mut s = String::new();
            let _ = writeln!(s, "{} = {}", name, rhs);
            for (n, ty) in fields.iter().filter(|(n, ty)| n != ty) {
                let _ = writeln!(s, "{} = {}", n, ty);
            }
            Ok(Some((s, true)))
        }
        TypeDefKind::Enum(e) => {
            // Zero-data union. Each tag becomes its own zero-data type.
            let mut variants: Vec<String> =
                e.cases.iter().map(|c| kebab_to_pascal(&c.name)).collect();
            variants.sort();
            let mut s = String::new();
            let _ = writeln!(s, "{} = {}", name, variants.join(" + "));
            for v in &variants {
                let _ = writeln!(s, "{} = Unit", v);
            }
            Ok(Some((s, true)))
        }
        TypeDefKind::Variant(v) => {
            // Variant — like an enum but some arms may carry a payload.
            // Data-carrying arms become 1-component products.
            let mut arms: Vec<(String, Option<String>)> = Vec::new();
            for c in &v.cases {
                let pname = kebab_to_pascal(&c.name);
                let payload = match &c.ty {
                    Some(t) => Some(render_type(resolve, t, external_use_paths, self_iface)?),
                    None => None,
                };
                arms.push((pname, payload));
            }
            arms.sort_by(|a, b| a.0.cmp(&b.0));
            let union_rhs = arms
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(" + ");
            let mut s = String::new();
            let _ = writeln!(s, "{} = {}", name, union_rhs);
            for (n, payload) in &arms {
                match payload {
                    Some(p) => {
                        let _ = writeln!(s, "{} = {}", n, p);
                    }
                    None => {
                        let _ = writeln!(s, "{} = Unit", n);
                    }
                }
            }
            Ok(Some((s, true)))
        }
        TypeDefKind::Flags(f) => {
            // Each flag is a Bool field; the whole thing is a product.
            let mut fields: Vec<String> =
                f.flags.iter().map(|fl| kebab_to_pascal(&fl.name)).collect();
            fields.sort();
            let mut s = String::new();
            let _ = writeln!(s, "{} = {}", name, fields.join(" * "));
            for fl in &fields {
                let _ = writeln!(s, "{} = Bool", fl);
            }
            Ok(Some((s, true)))
        }
        TypeDefKind::Tuple(t) => {
            // Anonymous positional product. Use _0, _1, … field names
            // (alphabetised by index).
            let mut fields: Vec<(String, String)> = Vec::new();
            for (i, ty) in t.types.iter().enumerate() {
                let n = format!("_{}", i);
                let r = render_type(resolve, ty, external_use_paths, self_iface)?;
                fields.push((n, r));
            }
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            // When every field shares the same rendered type and there
            // are at least 2 of them, collapse to the `T^N` repeat form.
            // This is both shorter and — more importantly — sidesteps the
            // "product components must be distinct types" rule that would
            // otherwise reject a WIT `tuple<u16, u16, u16, u16, u16, u16,
            // u16, u16>` (e.g. `wasi:sockets/types#ipv6-address`).
            let rhs = if fields.len() >= 2 && fields.iter().all(|(_, ty)| ty == &fields[0].1) {
                format!("{}^{}", fields[0].1, fields.len())
            } else {
                fields
                    .iter()
                    .map(|(_, ty)| ty.as_str())
                    .collect::<Vec<_>>()
                    .join(" * ")
            };
            Ok(Some((format!("{} = {}\n", name, rhs), false)))
        }
        TypeDefKind::Type(t) => {
            // Pure alias: `type foo = bar`. Cross-interface aliases are
            // intercepted by `external_alias_source` in `emit_interface`
            // before we get here, so any alias reaching this branch is
            // local-to-local.
            let r = render_type(resolve, t, external_use_paths, self_iface)?;
            Ok(Some((format!("{} = {}\n", name, r), false)))
        }
        TypeDefKind::List(t) => {
            let r = render_type(resolve, t, external_use_paths, self_iface)?;
            Ok(Some((format!("{} = List<{}>\n", name, r), false)))
        }
        TypeDefKind::Option(t) => {
            let r = render_type(resolve, t, external_use_paths, self_iface)?;
            Ok(Some((format!("{} = Option<{}>\n", name, r), false)))
        }
        TypeDefKind::Result(r) => {
            let ok = match &r.ok {
                Some(t) => render_type(resolve, t, external_use_paths, self_iface)?,
                None => "Unit".to_string(),
            };
            let err = match &r.err {
                Some(t) => render_type(resolve, t, external_use_paths, self_iface)?,
                None => "Unit".to_string(),
            };
            Ok(Some((
                format!("{} = Result<{}, {}>\n", name, ok, err),
                false,
            )))
        }
        TypeDefKind::Map(k, v) => {
            let kr = render_type(resolve, k, external_use_paths, self_iface)?;
            let vr = render_type(resolve, v, external_use_paths, self_iface)?;
            Ok(Some((format!("{} = Map<{}, {}>\n", name, kr, vr), false)))
        }
        TypeDefKind::Resource => {
            // Opaque resource — declare as a `Handle` newtype. Methods
            // (own/borrow consumers) are emitted as ordinary free fns by
            // `emit_function`, gated by codegen support.
            Ok(Some((format!("{} = Handle\n", name), false)))
        }
        TypeDefKind::Handle(h) => {
            // A `type foo = own<bar>` (or `borrow<bar>`) alias: render as
            // the target resource's PascalCase name. Own/borrow is
            // intentionally invisible at the source level.
            let target = match h {
                Handle::Own(id) | Handle::Borrow(id) => *id,
            };
            let target_name = resolve.types[target]
                .name
                .as_deref()
                .map(kebab_to_pascal)
                .unwrap_or_else(|| "Unknown".into());
            Ok(Some((format!("{} = {}\n", name, target_name), false)))
        }
        TypeDefKind::Future(_) => Err("future (v1 skips futures)".into()),
        TypeDefKind::Stream(_) => Err("stream (v1 skips streams)".into()),
        TypeDefKind::FixedLengthList(_, _) => Err("fixed-length list (not yet supported)".into()),
        TypeDefKind::Unknown => Err("unknown type kind".into()),
    }
}

/// Per-batch context `emit_function` needs beyond the function itself:
/// the owning interface's identity plus the install-set-wide name census
/// that drives collision qualification.
struct FnEmitCtx<'a> {
    iface_name: &'a str,
    fn_name_uses: &'a BTreeMap<String, u32>,
}

fn emit_function(
    resolve: &Resolve,
    ctx: &FnEmitCtx<'_>,
    name: &str,
    func: &Function,
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<(String, String, bool), String> {
    // A resource's functions bind like free ones, the resource handle
    // one more input: `[method]error.trace` is `Error => Trace`,
    // `[static]connection.open` is `String => Result<Open, Error>`, a
    // `[constructor]` constructs the resource itself. Their names are
    // the bare leaf, never interface-qualified.
    let resource_fn = match &func.kind {
        FunctionKind::Freestanding => false,
        FunctionKind::Method(_) | FunctionKind::Static(_) | FunctionKind::Constructor(_) => true,
        FunctionKind::AsyncFreestanding
        | FunctionKind::AsyncMethod(_)
        | FunctionKind::AsyncStatic(_) => return Err("async (v1 skips async)".into()),
        FunctionKind::Getter
        | FunctionKind::Setter
        | FunctionKind::MethodGetter(_)
        | FunctionKind::MethodSetter(_)
        | FunctionKind::StaticGetter(_)
        | FunctionKind::StaticSetter(_) => return Err("accessor".into()),
    };
    if let Some(p) = func
        .params
        .iter()
        .find(|p| !crate::codegen::wit_param_passes(resolve, &p.ty))
    {
        return Err(format!(
            "parameter `{}` (no Canon value passes as it)",
            p.name
        ));
    }
    let leaf = match func.kind {
        FunctionKind::Constructor(id) => resolve.types[id].name.as_deref().unwrap_or(name),
        _ => func.item_name(),
    };
    let camel = kebab_to_camel(leaf);

    // Build the param product. Each WIT parameter becomes a component
    // typed by its declared WIT type; we surface the parameter *name*
    // only through the type (Canon has no named parameters), so two
    // params of the same WIT type force a newtype on the caller's side
    // anyway — same situation as hand-written stdlib bindings.
    let mut params: Vec<String> = Vec::new();
    for p in &func.params {
        params.push(render_type(resolve, &p.ty, external_use_paths, self_iface)?);
    }
    // Canon requires alphabetical product components; if two are
    // the same type that's an error the user (or the std/ wrapper)
    // must resolve. We sort here so the source is always valid for
    // the common single-of-each-type case.
    params.sort();

    // A name that collides across the install set (two interfaces both
    // exporting `get-resolution`) takes the interface's zero-data
    // capability marker as the *first* input (`MonotonicClock => …`), so
    // two same-bodied mints form one constructor family selected by the
    // marker; the codegen drops the Unit marker so the WIT call keeps
    // its real arity. The string body carries the WIT fragment verbatim
    // — no camelCase-to-kebab derivation.
    let collides = !resource_fn && ctx.fn_name_uses.get(&camel).copied().unwrap_or(0) > 1;

    // The binding's return type and its minted result newtype. Every
    // binding is a types-only anonymous constructor keyed by the type it
    // constructs, so each mints a distinct newtype rather than reusing a
    // WIT type name — that keeps a binding's constructed name from ever
    // colliding with a hand-written wrapper's type (the monotonic
    // `Mark = Int` wrapper vs the system-clock `instant` record). The
    // mint is the WIT name, never prefixed: the interface's folder is
    // its module, so the two `now`s are `monotonic-clock.Now` and
    // `system-clock.Now`.
    let mint_name = kebab_to_pascal(leaf);
    let (ctor_return, mints) = if matches!(func.kind, FunctionKind::Constructor(_)) {
        (mint_name, Vec::new())
    } else {
        binding_return(resolve, func, &mint_name, external_use_paths, self_iface)?
    };
    let used_capability = collides;
    let mut input_components: Vec<String> = Vec::new();
    if collides {
        input_components.push(kebab_to_pascal(ctx.iface_name));
    }
    input_components.extend(params);
    let input_str = match input_components.as_slice() {
        [] => "Unit".to_string(),
        // A generic input keeps its parens (`(List<String>) => …`).
        [one] if one.contains('<') => format!("({one})"),
        [one] => one.clone(),
        many => format!("({})", many.join(" * ")),
    };

    let mut decl = String::new();
    for (mint_name, mint_body) in &mints {
        let _ = writeln!(decl, "{mint_name} = {mint_body}\n");
    }
    let _ = writeln!(decl, "{input_str} => {ctor_return} {{\n    \"{name}\"\n}}");

    // The declaration is keyed for alphabetical emission by the type it
    // constructs (the loader indexes anonymous constructors by that
    // name), not by the WIT leaf name.
    Ok((constructed_key(&ctor_return), decl, used_capability))
}

/// The name an anonymous-constructor binding is indexed and sorted under:
/// its constructed type, with `Result`/`Option`/`Future` peeled to the
/// payload (mirrors `ast::constructed_type_name`).
fn constructed_key(ctor_return: &str) -> String {
    let s = ctor_return.trim();
    for wrapper in ["Result<", "Option<", "Future<"] {
        if let Some(rest) = s.strip_prefix(wrapper) {
            let inner = rest.trim_start();
            let head: String = inner
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            return head;
        }
    }
    s.to_string()
}

/// Computes a binding constructor's return type and the minted result
/// newtypes it declares. The mint always aliases the WIT result (the
/// `ok` payload for a `result`, the inner type for an `option`, the whole
/// type otherwise), so the constructor's constructed name is `mint_name`
/// — unique, and never a WIT type name that a wrapper might also declare;
/// a list of tuples adds the `Item` naming its element.
fn binding_return(
    resolve: &Resolve,
    func: &Function,
    mint_name: &str,
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<(String, Vec<(String, String)>), String> {
    let mint = mint_name.to_string();
    let Some(t) = &func.result else {
        // No WIT result — a pure effect. Mint a `Unit` marker so the
        // constructor still has a distinct constructed type.
        return Ok((mint.clone(), vec![(mint, "Unit".to_string())]));
    };
    match structural_kind(resolve, t) {
        StructuralKind::Result { ok, err } => {
            let err_str = match err {
                Some(e) => render_type(resolve, &e, external_use_paths, self_iface)?,
                None => "Unit".to_string(),
            };
            let ok_str = match ok {
                Some(ok_ty) => render_type(resolve, &ok_ty, external_use_paths, self_iface)?,
                None => "Unit".to_string(),
            };
            Ok((format!("Result<{mint}, {err_str}>"), vec![(mint, ok_str)]))
        }
        StructuralKind::Plain => {
            let ty_str = render_type(resolve, t, external_use_paths, self_iface)?;
            Ok((mint.clone(), vec![(mint, ty_str)]))
        }
        StructuralKind::Tuples(parts) => {
            let repeat = repeat(resolve, &parts, external_use_paths, self_iface)?;
            let item = format!("{mint}Item");
            Ok((
                mint.clone(),
                vec![(mint, format!("List<{item}>")), (item, repeat)],
            ))
        }
    }
}

/// A tuple whose parts share one type, as the repetition `T^N` — Canon
/// has no positional product, and a repetition is one only by name.
fn repeat(
    resolve: &Resolve,
    parts: &[Type],
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<String, String> {
    let rendered = parts
        .iter()
        .map(|p| render_type(resolve, p, external_use_paths, self_iface))
        .collect::<Result<Vec<_>, _>>()?;
    match rendered.as_slice() {
        [first, rest @ ..] if !rest.is_empty() && rest.iter().all(|r| r == first) => {
            Ok(format!("{first}^{}", rendered.len()))
        }
        _ => Err(format!(
            "inline tuple of arity {} with parts of different types",
            parts.len()
        )),
    }
}

enum StructuralKind {
    /// An inline `result<ok, err>` — the mint aliases the `ok` payload and
    /// the constructor returns `Result<mint, err>`, so a wrapper's `?`
    /// still sees a `Result`.
    Result { ok: Option<Type>, err: Option<Type> },
    /// A bare primitive, a named type, an `option`, or a `list` — the mint
    /// aliases the whole rendered type and the constructor returns the
    /// mint directly. Wrapping `option`/`list` in the mint (rather than
    /// minting the inner) keeps a zero-arg constructor's result type equal
    /// to its constructed name, which is what call-site inference expects.
    Plain,
    /// A `list` of an inline `tuple` — the mint is a list of an `Item`
    /// naming the tuple's repetition.
    Tuples(Vec<Type>),
}

/// Classifies a WIT result type for `binding_return`, walking transparent
/// aliases through to an inline `result`. A named type (even one whose
/// underlying kind is `result`) is `Plain` — the mint aliases it wholesale.
fn structural_kind(resolve: &Resolve, t: &Type) -> StructuralKind {
    let Type::Id(id) = t else {
        return StructuralKind::Plain;
    };
    let td = &resolve.types[*id];
    if td.name.is_some() {
        return StructuralKind::Plain;
    }
    match &td.kind {
        TypeDefKind::Result(r) => StructuralKind::Result {
            ok: r.ok,
            err: r.err,
        },
        TypeDefKind::Type(inner) => structural_kind(resolve, inner),
        TypeDefKind::List(Type::Id(elem)) => match &resolve.types[*elem] {
            TypeDef {
                name: None,
                kind: TypeDefKind::Tuple(t),
                ..
            } => StructuralKind::Tuples(t.types.clone()),
            _ => StructuralKind::Plain,
        },
        _ => StructuralKind::Plain,
    }
}

/// How a binding spells WIT type `t` — what codegen matches a
/// binding's inputs against to pass them in the WIT's order.
pub(crate) fn spelling(resolve: &Resolve, t: &Type) -> Option<String> {
    let (any, _) = resolve.interfaces.iter().next()?;
    render_type(resolve, t, &mut BTreeSet::new(), any).ok()
}

/// Render a WIT `Type` as Canon source. Returns `Err` for unsupported
/// shapes (resource/handle/future/stream).
///
/// `external_use_paths` is the accumulator for cross-interface references
/// the caller will emit as `use ` lines at the top of the file.
fn render_type(
    resolve: &Resolve,
    t: &Type,
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<String, String> {
    match t {
        Type::Bool => Ok("Bool".into()),
        // All WIT integer widths collapse to `Int` per the design doc.
        Type::U8
        | Type::U16
        | Type::U32
        | Type::U64
        | Type::S8
        | Type::S16
        | Type::S32
        | Type::S64 => Ok("Int".into()),
        Type::F32 | Type::F64 => Ok("Float".into()),
        Type::Char => Ok("String".into()),
        Type::String => Ok("String".into()),
        Type::ErrorContext => Err("error-context".into()),
        Type::Id(id) => render_type_id(resolve, *id, external_use_paths, self_iface),
    }
}

fn render_type_id(
    resolve: &Resolve,
    id: TypeId,
    external_use_paths: &mut BTreeSet<String>,
    self_iface: InterfaceId,
) -> Result<String, String> {
    let td = &resolve.types[id];

    // Named, interface-owned type — use its bare PascalCase name. If the
    // owning interface is a different one, record the cross-interface
    // dependency so we emit a `use` line at the top.
    if let (Some(name), TypeOwner::Interface(owner)) = (&td.name, &td.owner) {
        if *owner != self_iface {
            if let Some(path) = interface_use_path(resolve, *owner) {
                external_use_paths.insert(path);
            }
        }
        return Ok(kebab_to_pascal(name));
    }

    // Anonymous (inline) — recurse into the kind.
    match &td.kind {
        TypeDefKind::List(t) => Ok(format!(
            "List<{}>",
            render_type(resolve, t, external_use_paths, self_iface)?
        )),
        TypeDefKind::Option(t) => Ok(format!(
            "Option<{}>",
            render_type(resolve, t, external_use_paths, self_iface)?
        )),
        TypeDefKind::Result(r) => {
            let ok = match &r.ok {
                Some(t) => render_type(resolve, t, external_use_paths, self_iface)?,
                None => "Unit".into(),
            };
            let err = match &r.err {
                Some(t) => render_type(resolve, t, external_use_paths, self_iface)?,
                None => "Unit".into(),
            };
            Ok(format!("Result<{}, {}>", ok, err))
        }
        TypeDefKind::Tuple(t) => {
            // Anonymous tuple in argument/return position. Canon has no
            // anonymous product — bail with a clear message so the caller
            // turns it into a skipped item.
            Err(format!(
                "inline tuple of arity {} (introduce a named record in the WIT)",
                t.types.len()
            ))
        }
        TypeDefKind::Type(t) => render_type(resolve, t, external_use_paths, self_iface),
        TypeDefKind::Resource => {
            // Inline (unnamed) `resource` references shouldn't appear in
            // well-formed WIT — every resource has a name. The named-case
            // early return above handles the normal path; this arm just
            // surfaces a clear error if the impossible happens.
            Err("anonymous resource".into())
        }
        TypeDefKind::Handle(h) => {
            // Anonymous `own<bar>` / `borrow<bar>` in a parameter or return
            // position. Render as the target's PascalCase name; the
            // ownership distinction is encoded in the canonical-ABI
            // lowering, not in the source-level type.
            let target = match h {
                Handle::Own(id) | Handle::Borrow(id) => *id,
            };
            let target_td = &resolve.types[target];
            if let TypeOwner::Interface(owner) = target_td.owner {
                if owner != self_iface {
                    if let Some(path) = interface_use_path(resolve, owner) {
                        external_use_paths.insert(path);
                    }
                }
            }
            match &target_td.name {
                Some(n) => Ok(kebab_to_pascal(n)),
                None => Err("handle to anonymous resource".into()),
            }
        }
        TypeDefKind::Future(_) => Err("future".into()),
        TypeDefKind::Stream(_) => Err("stream".into()),
        _ => {
            // Records/variants/enums/flags should always be named when
            // they appear here. If not, fall back to a synthetic name.
            if let Some(n) = &td.name {
                Ok(kebab_to_pascal(n))
            } else {
                Err("anonymous type without a name".into())
            }
        }
    }
}
