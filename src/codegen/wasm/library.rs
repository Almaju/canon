//! A library's component: the constructors declared at the top of its
//! `src/` exported as the functions of one WIT interface,
//! `canon:<package>/<package>` (docs/src/reference/packages.md § Using
//! a package without Canon).
//!
//! A constructor exports when its inputs and its result have a WIT
//! shape: a scalar, a string, a list, an option, a result, a product
//! (`record`), a union (`enum`, or `variant` where a variant carries a
//! payload) or a repetition (`tuple`); a newtype is its underlying type.
//! It is named after the type it constructs (`String * Style => Styled`
//! is `styled`), its inputs after their types; where that name is taken,
//! by a type of the interface or by another member of a constructor
//! family, after its inputs too (`styled-from-string-style`). One that
//! may block (it reaches a binding, `Print`, `Parallel` or `Race`) is an
//! `async func`.
//!
//! Each export is two core functions. The lifted one takes the flat
//! canonical-ABI parameters (or a pointer to them), writes them out in
//! the WIT's layout and calls the other, which reads each into Canon's
//! own (the same decoders an import's result reads through), calls the
//! constructor, and writes its result out in the WIT's layout (the
//! encoders an import's parameters go through). The lifted one hands it
//! back flat: returned, or through `task.return` for an async export.
use std::collections::{BTreeMap, HashSet};

use super::decode::{Decoders, Repr, Value, A, B, DST, ELEM_SRC};
use super::*;
use wit_parser::abi::{AbiVariant, WasmType};
use wit_parser::{Int, Resolve, SizeAlign, Type, TypeDefKind, WorldId};

/// A constructor the library exports.
pub(super) struct Export {
    func: FunctionDef,
    name: String,
    inputs: Vec<(Type, Value)>,
    result: Option<(Type, Value)>,
    blocking: bool,
}

/// The library's interface, its world, and what each export reads and
/// writes.
pub(super) struct Plan {
    pub(super) resolve: Resolve,
    pub(super) world: WorldId,
    interface: String,
    exports: Vec<Export>,
    sizes: SizeAlign,
    /// Constructors left out, each with why.
    pub(super) skipped: Vec<String>,
}

/// A constructor the interface may list, before its WIT is resolved.
struct Candidate {
    func: FunctionDef,
    constructed: String,
    inputs: Vec<(String, TypeExpr, String)>,
    result: Option<(TypeExpr, String)>,
    blocking: bool,
}

impl Plan {
    /// The library `roots` declare, its decoders registered in `decoders`.
    /// `Err` when the package's name is no WIT name.
    pub(super) fn new(
        ast: &OModule,
        package: &str,
        roots: &[FunctionDef],
        imports: Vec<String>,
        signature: Signature,
        decoders: &mut Decoders,
    ) -> Result<Plan, String> {
        if !is_wit_id(package) {
            return Err(format!(
                "`{package}` is no WIT package name: a library's folder is named in kebab-case"
            ));
        }
        let type_defs = build_type_defs_map(ast);
        let mut shapes = Shapes {
            type_defs: &type_defs,
            defs: BTreeMap::new(),
            owners: HashMap::new(),
            open: HashSet::new(),
        };
        let mut skipped = Vec::new();
        let blocking_names = blocking_names(ast);
        let mut candidates = Vec::new();
        let is_said = |func: &&FunctionDef| !crate::syntax::elaborate::is_made(&surface(func));
        for func in roots.iter().filter(is_said) {
            match shapes.candidate(ast, func, &blocking_names) {
                Some(Ok(c)) => candidates.push(c),
                Some(Err(why)) => skipped.push(why),
                None => {}
            }
        }
        let names = export_names(&candidates, &shapes.defs);
        loop {
            let text = world_text(package, &shapes.defs, &candidates, &names, &imports);
            let mut resolve = component::program_resolve(ast).clone();
            let pkg = resolve
                .push_source("library.wit", &text)
                .map_err(|e| format!("the library's WIT does not resolve: {e:#}"))?;
            let world = resolve
                .select_world(&[pkg], Some("library"))
                .expect("the library package declares its world");
            let iface = resolve.packages[pkg].interfaces[package];
            let sizes = decode::sizes(&resolve);
            let mut exports = Vec::new();
            let mut failed = Vec::new();
            for (i, c) in candidates.iter().enumerate() {
                let Some(name) = &names[i] else { continue };
                let wit = &resolve.interfaces[iface].functions[name];
                match export(
                    c, name, wit, &resolve, &sizes, &type_defs, signature, decoders,
                ) {
                    Some(e) => exports.push(e),
                    None => failed.push(i),
                }
            }
            if failed.is_empty() {
                return Ok(Plan {
                    resolve,
                    world,
                    interface: format!("canon:{package}/{package}"),
                    exports,
                    sizes,
                    skipped,
                });
            }
            for i in failed.into_iter().rev() {
                let c = candidates.remove(i);
                skipped.push(format!(
                    "{}: its inputs or result do not pass as their WIT",
                    surface(&c.func)
                ));
            }
        }
    }

    /// The constructors it exports.
    pub(super) fn exported(&self) -> Vec<FunctionDef> {
        self.exports.iter().map(|e| e.func.clone()).collect()
    }

    /// The `task.return` imports the exports take, in `run`'s slot of
    /// the import block: one per async export.
    pub(super) fn task_returns(&self) -> u32 {
        self.exports.iter().filter(|e| e.blocking).count() as u32
    }
}

/// A constructor's core parameters and results, as it is compiled.
pub(super) type Signature<'a> = &'a dyn Fn(&FunctionDef) -> (Vec<ValType>, Vec<ValType>);

/// The export of candidate `c` as WIT function `wit`, if every input
/// reads into the constructor's parameters and its result writes out.
#[allow(clippy::too_many_arguments)]
fn export(
    c: &Candidate,
    name: &str,
    wit: &wit_parser::Function,
    resolve: &Resolve,
    sizes: &SizeAlign,
    type_defs: &HashMap<String, TypeExpr>,
    signature: Signature,
    decoders: &mut Decoders,
) -> Option<Export> {
    let mut inputs = Vec::new();
    let mut params = Vec::new();
    for ((_, canon, _), w) in c.inputs.iter().zip(&wit.params) {
        let value = decoders.value(resolve, sizes, type_defs, &w.ty, canon)?;
        params.extend(repr_types(repr_of(decoders, &value)));
        inputs.push((w.ty, value));
    }
    let (core_params, core_results) = signature(&c.func);
    if params != core_params {
        return None;
    }
    let result = match (&c.result, &wit.result) {
        (Some((canon, _)), Some(ty)) => {
            let value = decoders.value(resolve, sizes, type_defs, ty, canon)?;
            if repr_types(repr_of(decoders, &value)) != core_results {
                return None;
            }
            Some((*ty, value))
        }
        (None, None) => None,
        _ => return None,
    };
    Some(Export {
        func: c.func.clone(),
        name: name.to_string(),
        inputs,
        result,
        blocking: c.blocking,
    })
}

fn repr_of(decoders: &Decoders, value: &Value) -> Repr {
    use wasm_encoder::PrimitiveValType as P;
    match value {
        Value::Prim(P::Bool) | Value::Handle => Repr::I32,
        Value::Prim(P::F32 | P::F64) => Repr::F64,
        Value::Prim(_) => Repr::I64,
        Value::Decoder(n) => match decoders.list[*n as usize] {
            decode::Decoder::Pair | decode::Decoder::List { .. } => Repr::Pair,
            _ => Repr::I32,
        },
    }
}

fn repr_types(repr: Repr) -> Vec<ValType> {
    match repr {
        Repr::I32 => vec![ValType::I32],
        Repr::I64 => vec![ValType::I64],
        Repr::F64 => vec![ValType::F64],
        Repr::Pair => vec![ValType::I32; 2],
    }
}

/// The names a reach into which may block: every binding's, and the
/// builtins that wait.
fn blocking_names(ast: &OModule) -> HashSet<String> {
    let mut names: HashSet<String> = ["Parallel", "Print", "Race"]
        .into_iter()
        .map(str::to_string)
        .collect();
    for item in &ast.items {
        if let Item::Function(f) = item {
            if f.extern_wasm.is_some() {
                names.insert(crate::checker::decl_key(f));
            }
        }
    }
    names
}

/// A constructor's name as its source spells it.
fn surface(func: &FunctionDef) -> String {
    crate::checker::decl_key(func)
}

/// The WIT name of a Canon name: its kebab-case, past any module
/// qualifier.
fn wit_name(name: &str) -> Option<String> {
    let plain = crate::syntax::written(name.rsplit('.').next().unwrap_or(name));
    let mut kebab = String::new();
    let mut prev: Option<char> = None;
    for c in plain.chars() {
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            kebab.push('-');
        }
        kebab.push(c.to_ascii_lowercase());
        prev = Some(c);
    }
    (is_wit_id(&kebab) && crate::bindgen::naming::kebab_to_pascal(&kebab) == plain).then_some(kebab)
}

/// A WIT identifier: lowercase words of letters and digits, each
/// starting with a letter, joined by `-`.
fn is_wit_id(s: &str) -> bool {
    s.split('-').all(|w| {
        w.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && w.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// Each candidate's WIT function name, `None` where two would share one.
fn export_names(candidates: &[Candidate], defs: &BTreeMap<String, String>) -> Vec<Option<String>> {
    let base: Vec<String> = candidates
        .iter()
        .map(|c| wit_name(&c.constructed).expect("a candidate's type has a WIT name"))
        .collect();
    let named: Vec<String> = candidates
        .iter()
        .zip(&base)
        .map(|(c, b)| {
            if base.iter().filter(|n| *n == b).count() == 1 && !defs.contains_key(b) {
                return b.clone();
            }
            let inputs: Vec<&str> = c.inputs.iter().map(|(n, _, _)| n.as_str()).collect();
            match inputs.is_empty() {
                true => format!("{b}-from-unit"),
                false => format!("{b}-from-{}", inputs.join("-")),
            }
        })
        .collect();
    named
        .iter()
        .map(|n| {
            (named.iter().filter(|m| *m == n).count() == 1 && !defs.contains_key(n))
                .then(|| n.clone())
        })
        .collect()
}

/// The library's WIT: its interface, and the world exporting it beside
/// the program's imports.
fn world_text(
    package: &str,
    defs: &BTreeMap<String, String>,
    candidates: &[Candidate],
    names: &[Option<String>],
    imports: &[String],
) -> String {
    let mut out = format!("package canon:{package};\n\ninterface {package} {{\n");
    for def in defs.values() {
        out.push_str(&format!("    {def}\n"));
    }
    for (c, name) in candidates.iter().zip(names) {
        let Some(name) = name else { continue };
        let params: Vec<String> = c
            .inputs
            .iter()
            .map(|(n, _, t)| format!("%{n}: {t}"))
            .collect();
        let result = c
            .result
            .as_ref()
            .map_or(String::new(), |(_, t)| format!(" -> {t}"));
        let kind = if c.blocking { "async func" } else { "func" };
        out.push_str(&format!(
            "    %{name}: {kind}({}){result};\n",
            params.join(", ")
        ));
    }
    out.push_str("}\n\nworld library {\n");
    for import in imports {
        out.push_str(&format!("    import {import};\n"));
    }
    out.push_str(&format!("    export {package};\n}}\n"));
    out
}

/// Canon types spelled as WIT, the interface's types declared as met.
struct Shapes<'a> {
    type_defs: &'a HashMap<String, TypeExpr>,
    /// Each declared type's definition, by its WIT name.
    defs: BTreeMap<String, String>,
    /// The Canon type each WIT name declares.
    owners: HashMap<String, String>,
    /// Types being declared, so a recursive one is refused.
    open: HashSet<String>,
}

impl Shapes<'_> {
    /// `func` as a candidate export: `None` when it is no constructor
    /// the interface lists (a command, a binding, a generic, a JSON
    /// key), `Err` when its inputs or result have no WIT shape.
    fn candidate(
        &mut self,
        ast: &OModule,
        func: &FunctionDef,
        blocking_names: &HashSet<String>,
    ) -> Option<Result<Candidate, String>> {
        if !func.anonymous
            || func.extern_wasm.is_some()
            || !func.generic_params.is_empty()
            || crate::ast::message_shape(func).is_some()
        {
            return None;
        }
        let self_ctor = extern_imports::is_self_ctor(func);
        let constructed = if self_ctor {
            func.receiver.as_ref()?.name.clone()
        } else {
            func.name.name.clone()
        };
        if !crate::ast::is_type_name(&constructed) || constructed == "JsonKey" {
            return None;
        }
        let surface = surface(func);
        let why = |what: String| Some(Err(format!("{surface}: {what}")));
        if wit_name(&constructed).is_none() {
            return why("its name has no WIT spelling".to_string());
        }
        let mut input_types: Vec<TypeExpr> = Vec::new();
        if !self_ctor {
            if let Some(r) = &func.receiver {
                input_types.push(named(&r.name));
            }
        }
        input_types.extend(func.params.iter().map(|p| p.ty.clone()));
        let mut inputs = Vec::new();
        // A capability carries nothing: the host fulfils the interface
        // it names, so the export takes no input for it.
        input_types.retain(|ty| !self.is_unit(ty));
        for ty in input_types {
            let Some(name) = named_type_name(&ty).and_then(|n| wit_name(&n)) else {
                return why("an input is no named type".to_string());
            };
            if inputs.iter().any(|(n, _, _)| *n == name) {
                return why(format!("two inputs are named `{name}`"));
            }
            match self.wit(&ty) {
                Ok(t) => inputs.push((name, ty, t)),
                Err(e) => return why(e),
            }
        }
        let result = if self.is_unit(&func.return_ty) {
            None
        } else {
            match self.wit(&func.return_ty) {
                Ok(t) => Some((func.return_ty.clone(), t)),
                Err(e) => return why(e),
            }
        };
        let item = Item::Function(func.clone());
        let blocking = crate::checker::reached_from(ast, &item)
            .iter()
            .any(|n| blocking_names.contains(n));
        Some(Ok(Candidate {
            func: func.clone(),
            constructed,
            inputs,
            result,
            blocking,
        }))
    }

    fn is_unit(&self, ty: &TypeExpr) -> bool {
        named_type_name(ty)
            .is_some_and(|n| resolve_alias_terminal_name(&n, self.type_defs) == "Unit")
    }

    /// `ty` spelled as WIT.
    fn wit(&mut self, ty: &TypeExpr) -> Result<String, String> {
        use wasm_encoder::PrimitiveValType as P;
        if let Some(prim) = resolves_to_scalar_prim(ty, self.type_defs) {
            return Ok(match prim {
                P::Bool => "bool",
                P::F64 => "f64",
                _ => "s64",
            }
            .to_string());
        }
        let terminal = named_type_name(ty).map(|n| resolve_alias_terminal_name(&n, self.type_defs));
        if resolves_to_string(ty, self.type_defs)
            || matches!(terminal.as_deref(), Some("Html" | "Json"))
        {
            return Ok("string".to_string());
        }
        let shown = crate::ast::type_expr_canonical(ty);
        let TypeExpr::Named { name, generics, .. } = ty else {
            return Err(format!("`{shown}` has no WIT shape"));
        };
        let arm = |s: &mut Self, t: &TypeExpr| -> Result<Option<String>, String> {
            match s.is_unit(t) {
                true => Ok(None),
                false => s.wit(t).map(Some),
            }
        };
        match (name.as_str(), generics.as_slice()) {
            ("List", [t]) => Ok(format!("list<{}>", self.wit(t)?)),
            ("Option", [t]) => Ok(format!("option<{}>", self.wit(t)?)),
            ("Result", [ok, err]) => Ok(match (arm(self, ok)?, arm(self, err)?) {
                (None, None) => "result".to_string(),
                (Some(o), None) => format!("result<{o}>"),
                (None, Some(e)) => format!("result<_, {e}>"),
                (Some(o), Some(e)) => format!("result<{o}, {e}>"),
            }),
            (_, []) => match self.type_defs.get(name).cloned() {
                Some(alias @ TypeExpr::Named { .. }) => self.wit(&alias),
                Some(TypeExpr::Repeat { ty, count, .. }) => {
                    let part = self.wit(&ty)?;
                    Ok(format!("tuple<{}>", vec![part; count as usize].join(", ")))
                }
                Some(TypeExpr::Product { fields, .. }) => self.declare(name, |s| {
                    let mut parts = Vec::new();
                    for field in &fields {
                        let field_name = named_type_name(field)
                            .and_then(|n| wit_name(&n))
                            .ok_or_else(|| format!("a part of `{name}` has no WIT name"))?;
                        parts.push(format!("%{field_name}: {}", s.wit(field)?));
                    }
                    Ok(("record", parts))
                }),
                Some(TypeExpr::Union { variants, .. }) => self.declare(name, |s| {
                    let mut cases = Vec::new();
                    let mut payloads = false;
                    let mut names: Vec<String> =
                        variants.iter().filter_map(named_type_name).collect();
                    names.sort();
                    for v in names {
                        let case = wit_name(&v)
                            .ok_or_else(|| format!("a variant of `{name}` has no WIT name"))?;
                        let payload = match s.type_defs.get(&v) {
                            Some(_) if !s.is_unit(&named(&v)) => Some(s.wit(&named(&v))?),
                            _ => None,
                        };
                        payloads |= payload.is_some();
                        cases.push(match payload {
                            Some(p) => format!("%{case}({p})"),
                            None => format!("%{case}"),
                        });
                    }
                    Ok((if payloads { "variant" } else { "enum" }, cases))
                }),
                _ => Err(format!("`{shown}` has no WIT shape")),
            },
            _ => Err(format!("`{shown}` has no WIT shape")),
        }
    }

    /// Declares Canon type `name` as the WIT type `body` builds (its
    /// keyword and parts), once, and names it.
    fn declare(
        &mut self,
        name: &str,
        body: impl FnOnce(&mut Self) -> Result<(&'static str, Vec<String>), String>,
    ) -> Result<String, String> {
        let wit = wit_name(name).ok_or_else(|| format!("`{name}` has no WIT name"))?;
        match self.owners.get(&wit) {
            Some(owner) if owner != name => {
                return Err(format!("`{name}` and `{owner}` share the WIT name `{wit}`"))
            }
            Some(_) if self.defs.contains_key(&wit) => return Ok(format!("%{wit}")),
            _ => {}
        }
        if !self.open.insert(name.to_string()) {
            return Err(format!("`{name}` is recursive, which WIT is not"));
        }
        self.owners.insert(wit.clone(), name.to_string());
        let built = body(self);
        self.open.remove(name);
        let (keyword, parts) = built?;
        self.defs.insert(
            wit.clone(),
            format!("{keyword} %{wit} {{ {} }}", parts.join(", ")),
        );
        Ok(format!("%{wit}"))
    }
}

fn named(name: &str) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: vec![],
        span: Default::default(),
    }
}

// ── Emission ────────────────────────────────────────────────────────────

/// A core function body written before its locals are known.
struct Body {
    params: u32,
    locals: Vec<ValType>,
    code: Vec<Instruction<'static>>,
}

impl Body {
    fn new(params: u32) -> Body {
        Body {
            params,
            locals: Vec::new(),
            code: Vec::new(),
        }
    }

    fn local(&mut self, ty: ValType) -> u32 {
        self.locals.push(ty);
        self.params + self.locals.len() as u32 - 1
    }

    fn op(&mut self, op: Instruction<'static>) {
        self.code.push(op);
    }

    fn finish(self) -> Function {
        let mut f = Function::new(self.locals.iter().map(|t| (1, *t)));
        for op in &self.code {
            f.instruction(op);
        }
        f.instruction(&Instruction::End);
        f
    }
}

fn core(t: WasmType) -> ValType {
    match t {
        WasmType::I32 | WasmType::Pointer | WasmType::Length => ValType::I32,
        WasmType::I64 | WasmType::PointerOrI64 => ValType::I64,
        WasmType::F32 => ValType::F32,
        WasmType::F64 => ValType::F64,
    }
}

/// The flat core values `ty` passes as, joined as the canonical ABI
/// joins a variant's cases.
fn flat(resolve: &Resolve, ty: &Type) -> Vec<ValType> {
    let mut storage = [WasmType::I32; 256];
    let mut flat = wit_parser::abi::FlatTypes::new(&mut storage);
    assert!(resolve.push_flat(ty, &mut flat), "a library type flattens");
    flat.to_vec().into_iter().map(core).collect()
}

/// Converts the value on the stack from a case's own flat type to the
/// variant's joined one (`widen`), or back.
fn coerce(b: &mut Body, from: ValType, to: ValType) {
    use ValType::*;
    let ops: &[Instruction<'static>] = match (from, to) {
        (I32, I64) => &[Instruction::I64ExtendI32U],
        (F32, I32) => &[Instruction::I32ReinterpretF32],
        (F32, I64) => &[Instruction::I32ReinterpretF32, Instruction::I64ExtendI32U],
        (F64, I64) => &[Instruction::I64ReinterpretF64],
        (I64, I32) => &[Instruction::I32WrapI64],
        (I32, F32) => &[Instruction::F32ReinterpretI32],
        (I64, F32) => &[Instruction::I32WrapI64, Instruction::F32ReinterpretI32],
        (I64, F64) => &[Instruction::F64ReinterpretI64],
        _ => &[],
    };
    for op in ops {
        b.op(op.clone());
    }
}

/// The cases of a variant-like type: its discriminant's width and each
/// case's payload.
fn cases(resolve: &Resolve, ty: &Type) -> Option<(Int, Vec<Option<Type>>)> {
    let Type::Id(id) = ty else { return None };
    match &resolve.types[*id].kind {
        TypeDefKind::Option(t) => Some((Int::U8, vec![None, Some(*t)])),
        TypeDefKind::Result(r) => Some((Int::U8, vec![r.ok, r.err])),
        TypeDefKind::Variant(v) => Some((v.tag(), v.cases.iter().map(|c| c.ty).collect())),
        _ => None,
    }
}

fn mem(offset: u32, align: u32) -> MemArg {
    mem_arg(offset as u64, align)
}

/// Stores `ty`'s flat values, held in `vals`, at `addr + offset` in
/// the WIT's layout.
fn spill(
    b: &mut Body,
    resolve: &Resolve,
    sizes: &SizeAlign,
    ty: &Type,
    vals: &[u32],
    addr: u32,
    offset: u32,
) {
    let store = |b: &mut Body, val: u32, op: Instruction<'static>| {
        b.op(Instruction::LocalGet(addr));
        b.op(Instruction::LocalGet(val));
        b.op(op);
    };
    match ty {
        Type::Bool | Type::U8 | Type::S8 => {
            store(b, vals[0], Instruction::I32Store8(mem(offset, 0)))
        }
        Type::U16 | Type::S16 => store(b, vals[0], Instruction::I32Store16(mem(offset, 1))),
        Type::U32 | Type::S32 | Type::Char => {
            store(b, vals[0], Instruction::I32Store(mem(offset, 2)))
        }
        Type::U64 | Type::S64 => store(b, vals[0], Instruction::I64Store(mem(offset, 3))),
        Type::F32 => store(b, vals[0], Instruction::F32Store(mem(offset, 2))),
        Type::F64 => store(b, vals[0], Instruction::F64Store(mem(offset, 3))),
        Type::String => {
            store(b, vals[0], Instruction::I32Store(mem(offset, 2)));
            store(b, vals[1], Instruction::I32Store(mem(offset + 4, 2)));
        }
        Type::ErrorContext => unreachable!("a library type holds no error context"),
        Type::Id(id) => {
            if let Some((tag, payloads)) = cases(resolve, ty) {
                store(b, vals[0], disc_store(tag, offset));
                let joined = flat(resolve, ty);
                let at = offset + payload_offset(sizes, tag, &payloads);
                for (d, payload) in payloads.iter().enumerate() {
                    let Some(payload) = payload else { continue };
                    b.op(Instruction::LocalGet(vals[0]));
                    b.op(Instruction::I32Const(d as i32));
                    b.op(Instruction::I32Eq);
                    b.op(Instruction::If(BlockType::Empty));
                    let own = flat(resolve, payload);
                    let locals: Vec<u32> = own
                        .iter()
                        .enumerate()
                        .map(|(k, t)| {
                            b.op(Instruction::LocalGet(vals[k + 1]));
                            coerce(b, joined[k + 1], *t);
                            let l = b.local(*t);
                            b.op(Instruction::LocalSet(l));
                            l
                        })
                        .collect();
                    spill(b, resolve, sizes, payload, &locals, addr, at);
                    b.op(Instruction::End);
                }
                return;
            }
            match &resolve.types[*id].kind {
                TypeDefKind::Type(t) => spill(b, resolve, sizes, t, vals, addr, offset),
                TypeDefKind::List(_) => spill(b, resolve, sizes, &Type::String, vals, addr, offset),
                TypeDefKind::Handle(_) => store(b, vals[0], Instruction::I32Store(mem(offset, 2))),
                TypeDefKind::Enum(e) => store(b, vals[0], disc_store(e.tag(), offset)),
                TypeDefKind::Record(r) => {
                    let types: Vec<Type> = r.fields.iter().map(|f| f.ty).collect();
                    spill_parts(b, resolve, sizes, &types, vals, addr, offset);
                }
                TypeDefKind::Tuple(t) => {
                    spill_parts(b, resolve, sizes, &t.types, vals, addr, offset)
                }
                _ => unreachable!("a library type is one the interface declares"),
            }
        }
    }
}

fn spill_parts(
    b: &mut Body,
    resolve: &Resolve,
    sizes: &SizeAlign,
    types: &[Type],
    vals: &[u32],
    addr: u32,
    offset: u32,
) {
    let mut next = 0;
    for (ty, at) in types.iter().zip(sizes.field_offsets(types.iter())) {
        let n = flat(resolve, ty).len();
        let at = offset + at.0.size_wasm32() as u32;
        spill(b, resolve, sizes, ty, &vals[next..next + n], addr, at);
        next += n;
    }
}

/// Pushes `ty`'s flat values, read from `addr + offset` in the WIT's
/// layout.
fn load(b: &mut Body, resolve: &Resolve, sizes: &SizeAlign, ty: &Type, addr: u32, offset: u32) {
    let read = |b: &mut Body, op: Instruction<'static>| {
        b.op(Instruction::LocalGet(addr));
        b.op(op);
    };
    match ty {
        Type::Bool | Type::U8 => read(b, Instruction::I32Load8U(mem(offset, 0))),
        Type::S8 => read(b, Instruction::I32Load8S(mem(offset, 0))),
        Type::U16 => read(b, Instruction::I32Load16U(mem(offset, 1))),
        Type::S16 => read(b, Instruction::I32Load16S(mem(offset, 1))),
        Type::U32 | Type::S32 | Type::Char => read(b, Instruction::I32Load(mem(offset, 2))),
        Type::U64 | Type::S64 => read(b, Instruction::I64Load(mem(offset, 3))),
        Type::F32 => read(b, Instruction::F32Load(mem(offset, 2))),
        Type::F64 => read(b, Instruction::F64Load(mem(offset, 3))),
        Type::String => {
            read(b, Instruction::I32Load(mem(offset, 2)));
            read(b, Instruction::I32Load(mem(offset + 4, 2)));
        }
        Type::ErrorContext => unreachable!("a library type holds no error context"),
        Type::Id(id) => {
            if let Some((tag, payloads)) = cases(resolve, ty) {
                let joined = flat(resolve, ty);
                let slots: Vec<u32> = joined.iter().map(|t| b.local(*t)).collect();
                read(b, disc_load(tag, offset));
                b.op(Instruction::LocalSet(slots[0]));
                let at = offset + payload_offset(sizes, tag, &payloads);
                for (d, payload) in payloads.iter().enumerate() {
                    let Some(payload) = payload else { continue };
                    b.op(Instruction::LocalGet(slots[0]));
                    b.op(Instruction::I32Const(d as i32));
                    b.op(Instruction::I32Eq);
                    b.op(Instruction::If(BlockType::Empty));
                    load(b, resolve, sizes, payload, addr, at);
                    let own = flat(resolve, payload);
                    for (k, t) in own.iter().enumerate().rev() {
                        coerce(b, *t, joined[k + 1]);
                        b.op(Instruction::LocalSet(slots[k + 1]));
                    }
                    b.op(Instruction::End);
                }
                for slot in slots {
                    b.op(Instruction::LocalGet(slot));
                }
                return;
            }
            match &resolve.types[*id].kind {
                TypeDefKind::Type(t) => load(b, resolve, sizes, t, addr, offset),
                TypeDefKind::List(_) => load(b, resolve, sizes, &Type::String, addr, offset),
                TypeDefKind::Handle(_) => read(b, Instruction::I32Load(mem(offset, 2))),
                TypeDefKind::Enum(e) => read(b, disc_load(e.tag(), offset)),
                TypeDefKind::Record(r) => {
                    let types: Vec<Type> = r.fields.iter().map(|f| f.ty).collect();
                    load_parts(b, resolve, sizes, &types, addr, offset);
                }
                TypeDefKind::Tuple(t) => load_parts(b, resolve, sizes, &t.types, addr, offset),
                _ => unreachable!("a library type is one the interface declares"),
            }
        }
    }
}

fn load_parts(
    b: &mut Body,
    resolve: &Resolve,
    sizes: &SizeAlign,
    types: &[Type],
    addr: u32,
    offset: u32,
) {
    for (ty, at) in types.iter().zip(sizes.field_offsets(types.iter())) {
        load(
            b,
            resolve,
            sizes,
            ty,
            addr,
            offset + at.0.size_wasm32() as u32,
        );
    }
}

fn payload_offset(sizes: &SizeAlign, tag: Int, payloads: &[Option<Type>]) -> u32 {
    sizes
        .payload_offset(tag, payloads.iter().map(Option::as_ref))
        .size_wasm32() as u32
}

fn disc_store(tag: Int, offset: u32) -> Instruction<'static> {
    match tag {
        Int::U8 => Instruction::I32Store8(mem(offset, 0)),
        Int::U16 => Instruction::I32Store16(mem(offset, 1)),
        _ => Instruction::I32Store(mem(offset, 2)),
    }
}

fn disc_load(tag: Int, offset: u32) -> Instruction<'static> {
    match tag {
        Int::U8 => Instruction::I32Load8U(mem(offset, 0)),
        Int::U16 => Instruction::I32Load16U(mem(offset, 1)),
        _ => Instruction::I32Load(mem(offset, 2)),
    }
}

/// An export's two core functions: the lifted one's type, then the
/// reading one's.
pub(super) struct Thunk {
    lifted_ty: u32,
    inner_ty: u32,
    /// The `task.return` import's type, for an async export.
    task_return_ty: Option<u32>,
}

impl WasmGen<'_> {
    fn plan(&self) -> &Plan {
        self.library.as_ref().expect("a library build")
    }

    fn wit_func(&self, e: &Export) -> &wit_parser::Function {
        let plan = self.plan();
        let iface = plan.resolve.worlds[plan.world]
            .exports
            .values()
            .find_map(|item| match item {
                wit_parser::WorldItem::Interface { id, .. } => Some(*id),
                _ => None,
            })
            .expect("the library world exports its interface");
        &plan.resolve.interfaces[iface].functions[&e.name]
    }

    /// Registers every export's core types, before the type section is
    /// written.
    pub(super) fn library_types(&mut self) -> Vec<Thunk> {
        let plan = self.plan();
        let shapes: Vec<_> = plan
            .exports
            .iter()
            .map(|e| {
                let wit = self.wit_func(e);
                let variant = match e.blocking {
                    true => AbiVariant::GuestExportAsyncStackful,
                    false => AbiVariant::GuestExport,
                };
                let sig = plan.resolve.wasm_signature(variant, wit);
                let params: Vec<ValType> = sig.params.into_iter().map(core).collect();
                let results: Vec<ValType> = sig.results.into_iter().map(core).collect();
                let task_return: Option<Vec<ValType>> = e.blocking.then(|| match &wit.result {
                    None => Vec::new(),
                    Some(ty) => {
                        let flat = flat(&plan.resolve, ty);
                        match flat.len() > Resolve::MAX_FLAT_PARAMS {
                            true => vec![ValType::I32],
                            false => flat,
                        }
                    }
                });
                let inner: Vec<ValType> = e.result.iter().map(|_| ValType::I32).collect();
                (params, results, task_return, inner)
            })
            .collect();
        shapes
            .into_iter()
            .map(|(params, results, task_return, inner)| Thunk {
                lifted_ty: self.get_or_add_wasm_type(&params, &results),
                inner_ty: self.get_or_add_wasm_type(&[ValType::I32], &inner),
                task_return_ty: task_return.map(|p| self.get_or_add_wasm_type(&p, &[])),
            })
            .collect()
    }

    /// Each thunk's core functions' types, in function order.
    pub(super) fn library_funcs(thunks: &[Thunk]) -> impl Iterator<Item = u32> + '_ {
        thunks.iter().flat_map(|t| [t.lifted_ty, t.inner_ty])
    }

    /// The `task.return` imports of the async exports, in `run`'s slot.
    pub(super) fn library_imports(&self, thunks: &[Thunk], imports: &mut ImportSection) {
        let plan = self.plan();
        let module = format!("[export]{}", plan.interface);
        for (e, t) in plan.exports.iter().zip(thunks) {
            if let Some(ty) = t.task_return_ty {
                imports.import(
                    &module,
                    &format!("[task-return]{}", e.name),
                    EntityType::Function(ty),
                );
            }
        }
    }

    /// The thunks' bodies, in function order from `first`: each
    /// export's lifted function, then its reading one.
    pub(super) fn library_bodies(&self, first: u32) -> Vec<Function> {
        let plan = self.plan();
        let mut out = Vec::new();
        let mut task_return = self.fn_task_return;
        for (i, e) in plan.exports.iter().enumerate() {
            let inner = first + 2 * i as u32 + 1;
            out.push(self.lifted_body(e, inner, task_return));
            out.push(self.inner_body(e));
            if e.blocking {
                task_return += 1;
            }
        }
        out
    }

    /// The exports' names, the lifted functions from `first`.
    pub(super) fn library_exports(&self, first: u32, exports: &mut ExportSection) {
        let plan = self.plan();
        for (i, e) in plan.exports.iter().enumerate() {
            let lift = if e.blocking {
                "[async-lift-stackful]"
            } else {
                ""
            };
            exports.export(
                &format!("{lift}{}#{}", plan.interface, e.name),
                ExportKind::Func,
                first + 2 * i as u32,
            );
        }
    }

    fn lifted_body(&self, e: &Export, inner: u32, task_return: u32) -> Function {
        let plan = self.plan();
        let (resolve, sizes) = (&plan.resolve, &plan.sizes);
        let wit = self.wit_func(e);
        let types: Vec<Type> = wit.params.iter().map(|p| p.ty).collect();
        let flats: Vec<Vec<ValType>> = types.iter().map(|t| flat(resolve, t)).collect();
        let count: usize = flats.iter().map(Vec::len).sum();
        let direct = count <= Resolve::MAX_FLAT_PARAMS;
        let mut b = Body::new(if direct { count as u32 } else { 1 });
        let area = if direct {
            let area = b.local(ValType::I32);
            let size = sizes.record(types.iter()).size.size_wasm32() as i32;
            b.op(Instruction::I32Const(size.max(1)));
            b.op(Instruction::Call(self.fn_alloc));
            b.op(Instruction::LocalSet(area));
            let vals: Vec<u32> = (0..count as u32).collect();
            spill_parts(&mut b, resolve, sizes, &types, &vals, area, 0);
            area
        } else {
            0
        };
        b.op(Instruction::LocalGet(area));
        b.op(Instruction::Call(inner));
        let Some((ty, _)) = &e.result else {
            if e.blocking {
                b.op(Instruction::Call(task_return));
            }
            return b.finish();
        };
        let flat_result = flat(resolve, ty);
        let limit = match e.blocking {
            true => Resolve::MAX_FLAT_PARAMS,
            false => Resolve::MAX_FLAT_RESULTS,
        };
        if flat_result.len() <= limit {
            let ret = b.local(ValType::I32);
            b.op(Instruction::LocalSet(ret));
            load(&mut b, resolve, sizes, ty, ret, 0);
        }
        if e.blocking {
            b.op(Instruction::Call(task_return));
        }
        b.finish()
    }

    /// `(params) -> result`: reads each input from the WIT's layout at
    /// local 0 into Canon's, calls the constructor, writes its result
    /// out in the WIT's layout and returns where.
    fn inner_body(&self, e: &Export) -> Function {
        let func_idx = self
            .compiled_user_funcs
            .iter()
            .find(|(_, _, f)| f.span == e.func.span && f.name.name == e.func.name.name)
            .map(|(idx, _, _)| *idx)
            .expect("an exported constructor is compiled");
        let plan = self.plan();
        let types: Vec<Type> = self.wit_func(e).params.iter().map(|p| p.ty).collect();
        let offsets = plan.sizes.field_offsets(types.iter());
        // The decoders' locals (`decode::SRC` … `ELEM_DST`), then an
        // i64 and an f64 to hold a scalar result.
        let mut f = Function::new([(7, ValType::I32), (1, ValType::I64), (1, ValType::F64)]);
        let (wide, float) = (8, 9);
        if e.result.is_some() {
            f.instruction(&Instruction::I32Const(8));
            f.instruction(&Instruction::Call(self.fn_alloc));
            f.instruction(&Instruction::LocalSet(ELEM_SRC));
        }
        for ((_, value), (offset, _)) in e.inputs.iter().zip(&offsets) {
            self.emit_value(value, 0, offset.size_wasm32() as u32, &mut f);
        }
        f.instruction(&Instruction::Call(func_idx));
        if let Some((ty, value)) = &e.result {
            let slot = |f: &mut Function, local: u32, store: Instruction<'static>| {
                f.instruction(&Instruction::LocalSet(local));
                f.instruction(&Instruction::LocalGet(ELEM_SRC));
                f.instruction(&Instruction::LocalGet(local));
                f.instruction(&store);
            };
            match self.repr(value) {
                Repr::Pair => {
                    f.instruction(&Instruction::LocalSet(B));
                    slot(&mut f, A, Instruction::I32Store(mem(0, 2)));
                    f.instruction(&Instruction::LocalGet(ELEM_SRC));
                    f.instruction(&Instruction::LocalGet(B));
                    f.instruction(&Instruction::I32Store(mem(4, 2)));
                }
                Repr::I32 => slot(&mut f, A, Instruction::I32Store(mem(0, 2))),
                Repr::I64 => slot(&mut f, wide, Instruction::I64Store(mem(0, 3))),
                Repr::F64 => slot(&mut f, float, Instruction::F64Store(mem(0, 3))),
            }
            let size = plan.sizes.size(ty).size_wasm32() as i32;
            f.instruction(&Instruction::I32Const(size.max(1)));
            f.instruction(&Instruction::Call(self.fn_alloc));
            f.instruction(&Instruction::LocalSet(DST));
            self.emit_store(value, ELEM_SRC, 0, DST, 0, &mut f);
            f.instruction(&Instruction::LocalGet(DST));
        }
        f.instruction(&Instruction::End);
        f
    }
}
