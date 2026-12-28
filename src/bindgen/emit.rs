//! Emit Canon source from a parsed `wit_parser::Resolve`.
//!
//! An interface is one `.can` file: its types, and a passage per function
//! whose one line is the function's WIT name. A record, enum, variant or
//! flags type gets a file of its own beside it, declaring it with its
//! parts.
//!
//! Out of scope: async functions, and shapes codegen has no lowering
//! for (tuples, flags, `char`, streams and futures outside the fused
//! bindings). Such an item is reported as skipped; the rest of the
//! interface is still emitted.

use std::collections::{BTreeMap, BTreeSet};

use wit_parser::{
    Function, FunctionKind, Handle, Interface, InterfaceId, Resolve, Type, TypeDef, TypeDefKind,
    TypeId, TypeOwner,
};

use super::naming::{interface_file_path, kebab_to_type, split_interface_id};
use crate::names::written;
use crate::written::laid;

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

/// A type as a source writes it, by each of what it may be.
#[derive(Clone, PartialEq)]
pub(crate) struct Written(Vec<String>);

impl Written {
    /// As a part of another.
    fn held(&self) -> String {
        match &self.0[..] {
            [one] => one.clone(),
            _ => format!("({self})"),
        }
    }
}

impl std::fmt::Display for Written {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0.join(" | "))
    }
}

struct Item {
    name: String,
    text: String,
    /// The names it is written with.
    mentions: Vec<String>,
}

/// A file before its imports are known.
struct Binding {
    path: String,
    items: Vec<Item>,
    /// The cases of its union, which need no declaration.
    cases: Vec<String>,
    urn: String,
    skipped: Vec<String>,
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
    for (qualified_id, (id, iface)) in ifaces {
        out.extend(emit_interface(resolve, id, iface, &qualified_id));
    }
    // A type another interface declares is imported, like any name from
    // another folder.
    let mut declarers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in &out {
        for item in &file.items {
            let modules = declarers.entry(item.name.clone()).or_default();
            modules.insert(module(&file.path));
        }
    }
    let sources = out.iter().map(|file| {
        let own = file.items.iter().map(|item| &item.name);
        let own: BTreeSet<&String> = own.chain(&file.cases).collect();
        let mentions = file.items.iter().flat_map(|item| &item.mentions);
        let imports = mentions.filter_map(|name| match declarers.get(name) {
            Some(from) if from.len() == 1 && !own.contains(name) => {
                Some(format!("{name} from {}", from.first()?))
            }
            _ => None,
        });
        let imports: BTreeSet<String> = imports.collect();
        let texts: Vec<&str> = file.items.iter().map(|item| &item.text[..]).collect();
        (texts.join("\n\n"), imports.into_iter().collect::<Vec<_>>())
    });
    let sources: Vec<(String, Vec<String>)> = sources.collect();
    let asked = sources
        .iter()
        .map(|(text, imports)| (&text[..], &imports[..]));
    let laid = laid(&asked.collect::<Vec<_>>());
    let written = out.into_iter().zip(laid).map(|(file, laid)| EmittedFile {
        relative_path: file.path,
        content: laid.expect("a binding reads"),
        urn: file.urn,
        skipped: file.skipped,
    });
    written.collect()
}

/// The module the file at `path` is in: `wasi.clocks.types`.
fn module(path: &str) -> String {
    let folders = path.rsplit_once('/').map_or("", |(folders, _)| folders);
    let names = folders.split('/').map(|f| f.split('@').next().unwrap_or(f));
    names.collect::<Vec<_>>().join(".")
}

/// The names that `text` is written with.
fn mentioned(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|w| w.starts_with(|c: char| c.is_alphabetic()));
    words.map(str::to_string).collect()
}

fn name(name: &str) -> Written {
    Written(vec![name.to_string()])
}

fn is(name: &str, body: Written) -> Item {
    let body = body.to_string();
    Item {
        name: name.to_string(),
        text: format!("{name} = {body}"),
        mentions: mentioned(&body),
    }
}

/// `parts` put together, two of one type numbered.
fn together(parts: Vec<Written>) -> Written {
    let each = parts.iter().enumerate().map(|(n, part)| {
        let before = parts[..n].iter().filter(|p| *p == part).count();
        match parts.iter().filter(|p| *p == part).count() {
            1 => part.held(),
            _ => format!("{} {}", part.held(), before + 1),
        }
    });
    name(&each.collect::<Vec<_>>().join(" & "))
}

/// `ok`, or `refusal`.
fn or(ok: Written, refusal: Written) -> Written {
    Written([ok.0, refusal.0].concat())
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
    self_iface: InterfaceId,
    iface: &Interface,
    qualified_id: &str,
) -> Vec<Binding> {
    let Some((ns, pkg, iface_name, ver)) = split_interface_id(qualified_id) else {
        return Vec::new();
    };
    let path = interface_file_path(&ns, &pkg, &iface_name, ver.as_deref());
    let mut type_files: Vec<Binding> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut skipped: Vec<String> = Vec::new();

    for (wit_name, type_id) in &iface.types {
        // A WIT `use other.{name}` is an import, no declaration.
        if is_external_alias(resolve, *type_id, self_iface) {
            continue;
        }
        let pascal = kebab_to_type(wit_name);
        match emit_type_decl(resolve, &pascal, *type_id) {
            Ok((decl, false)) => {
                items.extend(decl);
                taken.insert(pascal);
            }
            Ok((decl, true)) => {
                let is_union = |item: &&Item| item.name == pascal && item.text.contains(" | ");
                let cases = decl.iter().filter(is_union);
                let dir = path.trim_end_matches("main.can");
                type_files.push(Binding {
                    path: format!("{dir}{}/main.can", wit_name.to_lowercase()),
                    cases: cases.flat_map(|item| item.mentions.clone()).collect(),
                    items: decl,
                    urn: qualified_id.to_string(),
                    skipped: Vec::new(),
                });
            }
            Err(reason) => {
                skipped.push(format!("{qualified_id}: type {pascal} ({reason})"));
            }
        }
    }

    // A free function asks for its interface's capability, a zero-data
    // type of the name the interface has.
    let capability = written(&kebab_to_type(&iface_name)).to_string();
    let mut needs_capability = false;
    for (wit_name, func) in &iface.functions {
        match emit_function(resolve, &capability, wit_name, func) {
            // Two functions of one interface minting one name
            // (`[method]a.close` and `[method]b.close`) would be one
            // module's two `Close`s: the second is reported, not renamed.
            // A constructor constructs the resource declared above.
            Ok((gives, _))
                if taken.contains(&gives) && !matches!(func.kind, FunctionKind::Constructor(_)) =>
            {
                skipped.push(format!(
                    "{qualified_id}: fn {wit_name} (`{gives}` already names another declaration)"
                ));
            }
            Ok((gives, decl)) => {
                needs_capability |= matches!(func.kind, FunctionKind::Freestanding);
                items.extend(decl);
                taken.insert(gives);
            }
            Err(reason) => {
                skipped.push(format!("{qualified_id}: fn {wit_name} ({reason})"));
            }
        }
    }
    if needs_capability {
        items.push(is(&capability, name("Nothing")));
    }

    let mut files = vec![Binding {
        path,
        items,
        cases: Vec::new(),
        urn: qualified_id.to_string(),
        skipped,
    }];
    files.extend(type_files);
    files
}

/// Whether `type_id` is a transparent alias whose target is owned by a
/// different interface than `self_iface`. WIT models `use other.{name}` as
/// a local `TypeDefKind::Type(Type::Id(target))` alias where
/// `target.owner` is the other interface.
fn is_external_alias(resolve: &Resolve, type_id: TypeId, self_iface: InterfaceId) -> bool {
    let td = &resolve.types[type_id];
    let TypeDefKind::Type(Type::Id(target)) = td.kind else {
        return false;
    };
    td.owner == TypeOwner::Interface(self_iface)
        && matches!(resolve.types[target].owner, TypeOwner::Interface(other) if other != self_iface)
}

/// The declarations of a WIT type, and whether they are a module of their
/// own — the type and its parts: a record's fields, a variant's cases, a
/// flags type's flags, named as WIT names them. `Err(reason)` if the type
/// uses a feature we don't yet support (future, stream).
fn emit_type_decl(
    resolve: &Resolve,
    called: &str,
    type_id: TypeId,
) -> Result<(Vec<Item>, bool), String> {
    let alone = |body: Written| Ok((vec![is(called, body)], false));
    match &resolve.types[type_id].kind {
        TypeDefKind::Record(record) => {
            // Each field becomes its own newtype, which tells apart fields
            // that share a WIT type. A field named after its own type is
            // that type.
            let mut fields = Vec::new();
            let mut items = Vec::new();
            for f in &record.fields {
                let (field, ty) = (kebab_to_type(&f.name), render_type(resolve, &f.ty)?);
                if ty != name(&field) {
                    items.push(is(&field, ty));
                }
                fields.push(name(&field));
            }
            items.push(is(called, together(fields)));
            Ok((items, true))
        }
        TypeDefKind::Enum(e) => {
            let cases: Vec<String> = e.cases.iter().map(|c| kebab_to_type(&c.name)).collect();
            let mut items: Vec<Item> = cases.iter().filter_map(|c| bare_case(c)).collect();
            items.push(is(called, Written(cases.clone())));
            Ok((items, true))
        }
        TypeDefKind::Variant(v) => {
            let mut cases = Vec::new();
            let mut items = Vec::new();
            for c in &v.cases {
                let case = kebab_to_type(&c.name);
                match &c.ty {
                    Some(held) => items.push(is(&case, render_type(resolve, held)?)),
                    None => items.extend(bare_case(&case)),
                }
                cases.push(case);
            }
            items.push(is(called, Written(cases)));
            Ok((items, true))
        }
        TypeDefKind::Flags(f) => {
            let flags: Vec<String> = f.flags.iter().map(|f| kebab_to_type(&f.name)).collect();
            let all = flags.iter().map(|f| name(f)).collect();
            let mut items: Vec<Item> = flags.iter().map(|f| is(f, name("Bool"))).collect();
            items.push(is(called, together(all)));
            Ok((items, true))
        }
        TypeDefKind::Tuple(t) => {
            let parts = t.types.iter().map(|ty| render_type(resolve, ty));
            alone(together(parts.collect::<Result<_, _>>()?))
        }
        // Opaque: its methods take it like any other input.
        TypeDefKind::Resource => alone(name("Handle")),
        TypeDefKind::Map(k, v) => {
            let (key, value) = (render_type(resolve, k)?, render_type(resolve, v)?);
            alone(name(&format!("Map({} & {})", key.held(), value.held())))
        }
        TypeDefKind::Type(t) => alone(render_type(resolve, t)?),
        TypeDefKind::Future(_) => Err("future (v1 skips futures)".into()),
        TypeDefKind::Stream(_) => Err("stream (v1 skips streams)".into()),
        TypeDefKind::FixedLengthList(_, _) => Err("fixed-length list (not yet supported)".into()),
        TypeDefKind::Unknown => Err("unknown type kind".into()),
        TypeDefKind::List(_)
        | TypeDefKind::Option(_)
        | TypeDefKind::Result(_)
        | TypeDefKind::Handle(_) => alone(render_kind(resolve, type_id)?),
    }
}

/// The declaration of a case that carries nothing: it needs one only where
/// its name is already another type's.
fn bare_case(case: &str) -> Option<Item> {
    let core = crate::names::name(case);
    let is_taken =
        crate::checker::BUILTIN_TYPES.contains(&&core[..]) || crate::loader::is_prelude_name(&core);
    is_taken.then(|| is(case, name("Nothing")))
}

/// The name a function's passage gives, and its declarations.
fn emit_function(
    resolve: &Resolve,
    capability: &str,
    wit_name: &str,
    func: &Function,
) -> Result<(String, Vec<Item>), String> {
    // A resource's functions bind like free ones, the resource handle
    // one more input: `[method]error.trace` is `Error -> Trace`,
    // `[static]connection.open` is `Text -> Open | Error`, a
    // `[constructor]` constructs the resource itself. Their names are
    // the bare leaf, never interface-qualified.
    match &func.kind {
        FunctionKind::Freestanding
        | FunctionKind::Method(_)
        | FunctionKind::Static(_)
        | FunctionKind::Constructor(_) => {}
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
        .find(|p| !wit_param_passes(resolve, &p.ty))
    {
        return Err(format!(
            "parameter `{}` (no Canon value passes as it)",
            p.name
        ));
    }
    // Each WIT parameter becomes an input typed by its declared WIT type:
    // the parameter *name* is not surfaced, inputs have none.
    let params = func.params.iter().map(|p| render_type(resolve, &p.ty));
    let params: Vec<Written> = params.collect::<Result<_, _>>()?;

    // A free function touches the interface's capability, a zero-data
    // value only the program's entry receives, so reaching the host is
    // written in every header on the way. A resource's methods take their
    // handle instead.
    let is_free = matches!(func.kind, FunctionKind::Freestanding);
    let (inputs, world) = match (params.is_empty(), is_free) {
        (true, true) => (capability.to_string(), String::new()),
        (true, false) => ("Nothing".to_string(), String::new()),
        (false, true) => (together(params).to_string(), format!(" ! {capability}")),
        (false, false) => (together(params).to_string(), String::new()),
    };

    // The passage gives a type of its own rather than the WIT result's,
    // so that its name never collides with a hand-written wrapper's (the
    // monotonic `Mark = Int` wrapper vs the system-clock `instant`
    // record). It is the WIT name, never prefixed: the interface's folder
    // is its module, so the two `now`s are `monotonic-clock.Now` and
    // `system-clock.Now`.
    let leaf = match func.kind {
        FunctionKind::Constructor(id) => resolve.types[id].name.as_deref().unwrap_or(wit_name),
        _ => func.item_name(),
    };
    let gives = kebab_to_type(leaf);
    let (refusal, mut items) = match func.kind {
        FunctionKind::Constructor(_) => (None, Vec::new()),
        _ => binding_return(resolve, func, &gives)?,
    };
    let mut answers = name(&gives);
    answers
        .0
        .extend(refusal.into_iter().flat_map(|refusal| refusal.0));
    answers.0.dedup();
    let sides = format!("{inputs} -> {answers}");
    items.push(Item {
        name: gives.clone(),
        mentions: mentioned(&sides),
        text: format!("{sides}{world}\n  \"{wit_name}\""),
    });
    Ok((gives, items))
}

/// What a function may refuse with, and the types it mints: `gives` names
/// the WIT result (the `ok` payload for a `result`, the whole type
/// otherwise); a list of tuples adds the `Item` naming its element.
fn binding_return(
    resolve: &Resolve,
    func: &Function,
    gives: &str,
) -> Result<(Option<Written>, Vec<Item>), String> {
    let Some(t) = &func.result else {
        return Ok((None, vec![is(gives, name("Nothing"))]));
    };
    let held = |t: &Option<Type>| match t {
        Some(t) => render_type(resolve, t),
        None => Ok(name("Nothing")),
    };
    Ok(match structural_kind(resolve, t) {
        StructuralKind::Result { ok, err } => (Some(held(&err)?), vec![is(gives, held(&ok)?)]),
        StructuralKind::Plain => (None, vec![is(gives, render_type(resolve, t)?)]),
        StructuralKind::Tuples(parts) => {
            let item = format!("{gives}Item");
            let list = name(&format!("List({item})"));
            let repeat = repeat(resolve, &parts)?;
            (None, vec![is(gives, list), is(&item, repeat)])
        }
    })
}

/// A tuple whose parts share one type: Canon has no positional product,
/// and this one is told by its numbers.
fn repeat(resolve: &Resolve, parts: &[Type]) -> Result<Written, String> {
    let rendered = parts.iter().map(|p| render_type(resolve, p));
    let rendered = rendered.collect::<Result<Vec<_>, _>>()?;
    match &rendered[..] {
        [first, rest @ ..] if !rest.is_empty() && rest.iter().all(|r| r == first) => {
            Ok(together(rendered))
        }
        _ => Err(format!(
            "inline tuple of arity {} with parts of different types",
            parts.len()
        )),
    }
}

enum StructuralKind {
    /// An inline `result<ok, err>`: the mint names the `ok` payload, and
    /// the passage may refuse with `err`.
    Result { ok: Option<Type>, err: Option<Type> },
    /// A bare primitive, a named type, an `option`, or a `list` — the mint
    /// names the whole rendered type.
    Plain,
    /// A `list` of an inline `tuple` — the mint is a list of an `Item`
    /// naming the tuple's repetition.
    Tuples(Vec<Type>),
}

/// Classifies a WIT result type for `binding_return`, walking transparent
/// aliases through to an inline `result`. A named type (even one whose
/// underlying kind is `result`) is `Plain` — the mint names it wholesale.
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

/// How a binding writes WIT type `t`. `Err` for unsupported shapes
/// (future, stream, inline tuple).
pub(crate) fn render_type(resolve: &Resolve, t: &Type) -> Result<Written, String> {
    match t {
        Type::Bool => Ok(name("Bool")),
        // All WIT integer widths collapse to `Int` per the design doc.
        Type::U8
        | Type::U16
        | Type::U32
        | Type::U64
        | Type::S8
        | Type::S16
        | Type::S32
        | Type::S64 => Ok(name("Int")),
        Type::F32 | Type::F64 => Ok(name("Float")),
        Type::Char | Type::String => Ok(name("Text")),
        Type::ErrorContext => Err("error-context".into()),
        Type::Id(id) => {
            let td = &resolve.types[*id];
            match (&td.name, &td.owner) {
                (Some(named), TypeOwner::Interface(_)) => Ok(name(&kebab_to_type(named))),
                _ => render_kind(resolve, *id),
            }
        }
    }
}

/// What a WIT type is, written where it stands.
fn render_kind(resolve: &Resolve, id: TypeId) -> Result<Written, String> {
    let td = &resolve.types[id];
    let held = |t: &Option<Type>| match t {
        Some(t) => render_type(resolve, t),
        None => Ok(name("Nothing")),
    };
    match &td.kind {
        TypeDefKind::List(t) => {
            let of = render_type(resolve, t)?;
            Ok(name(&format!("List({of})")))
        }
        TypeDefKind::Option(t) => Ok(or(render_type(resolve, t)?, name("Nothing"))),
        TypeDefKind::Result(r) => Ok(or(held(&r.ok)?, held(&r.err)?)),
        TypeDefKind::Tuple(t) => Err(format!(
            "inline tuple of arity {} (introduce a named record in the WIT)",
            t.types.len()
        )),
        TypeDefKind::Type(t) => render_type(resolve, t),
        TypeDefKind::Handle(Handle::Own(target) | Handle::Borrow(target)) => {
            // Own and borrow are told apart by the canonical ABI, not by
            // the source.
            let target = resolve.types[*target].name.as_deref();
            let target = target.ok_or("handle to anonymous resource")?;
            Ok(name(&kebab_to_type(target)))
        }
        TypeDefKind::Future(_) => Err("future".into()),
        TypeDefKind::Stream(_) => Err("stream".into()),
        _ => match &td.name {
            Some(named) => Ok(name(&kebab_to_type(named))),
            None => Err("anonymous type without a name".into()),
        },
    }
}

/// Whether a WIT parameter has a Canon value that passes: a scalar
/// (not `char`, and not `f32`: Canon's `Float` is `f64`), a string, a
/// handle, or a list of values.
fn wit_param_passes(resolve: &Resolve, wit: &Type) -> bool {
    fn element(resolve: &Resolve, t: &Type) -> bool {
        let id = match t {
            Type::Char | Type::F32 | Type::ErrorContext => return false,
            Type::Id(id) => *id,
            _ => return true,
        };
        let each = |t: Option<&Type>| t.is_none_or(|t| element(resolve, t));
        match &resolve.types[id].kind {
            TypeDefKind::Type(t) | TypeDefKind::List(t) | TypeDefKind::Option(t) => {
                element(resolve, t)
            }
            TypeDefKind::Result(r) => each(r.ok.as_ref()) && each(r.err.as_ref()),
            TypeDefKind::Variant(v) => v.cases.iter().all(|c| each(c.ty.as_ref())),
            TypeDefKind::Record(r) => r.fields.iter().all(|f| element(resolve, &f.ty)),
            TypeDefKind::Enum(_) => true,
            _ => false,
        }
    }
    match wit {
        Type::Char | Type::F32 | Type::ErrorContext => false,
        Type::Id(id) => match &resolve.types[*id].kind {
            TypeDefKind::Type(inner) => wit_param_passes(resolve, inner),
            TypeDefKind::Handle(_) => true,
            TypeDefKind::List(elem) => element(resolve, elem),
            _ => false,
        },
        _ => true,
    }
}
