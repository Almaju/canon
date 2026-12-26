//! Canonical-ABI decode of an extern's indirect result, and encode of
//! its list parameters.
//!
//! An import whose result doesn't flatten to one core value writes it
//! into a return area; a decoder reads it back into Canon's own layout.
//! A list parameter whose elements don't already sit in Canon's slots
//! goes the other way: an encoder writes it out in the WIT's layout.
//! The WIT says where each value sits, the Canon type says where it
//! goes: the two walk in step (`register`), the pair keyed once, and
//! each compound becomes two core functions placed before
//! `$stream_next` (`WasmGen::fn_decoders`): its decoder `(src) ->
//! value`, then, past every decoder, its encoder. Scalars and handles
//! read and write inline.
use super::compile::emit_prim_load_widen;
use super::*;
use wit_parser::{Int, Resolve, SizeAlign, Type, TypeDefKind};

/// One value of a decoded shape: where it sits in the WIT layout and
/// how it reads.
#[derive(Clone, Debug)]
pub(super) struct Field {
    offset: u32,
    value: Value,
}

#[derive(Clone, Debug)]
pub(super) enum Value {
    /// A scalar, widened to Canon's `Int` / `Float`; `bool` stays i32.
    Prim(wasm_encoder::PrimitiveValType),
    /// A resource handle: one i32.
    Handle,
    /// A compound: a call to decoder `n`.
    Decoder(u32),
}

/// A compound shape, one core function each.
#[derive(Clone, Debug)]
pub(super) enum Decoder {
    /// `string`, or a `list<T>` whose canonical elements already sit in
    /// Canon's 8-byte slots (`string`, `s64`/`u64`, `f64`): the
    /// `(ptr, len)` pair as written.
    Pair,
    /// `list<T>` re-packed element by element into 8-byte slots, and
    /// back by its encoder.
    List { elem: Value, stride: u32 },
    /// `option`, `result`, `variant`, `enum`: a Canon union struct, tag
    /// at +0 and payload at +4. `cases[d]` is the WIT discriminant
    /// `d`'s Canon tag and payload.
    Union {
        disc: Int,
        payload: u32,
        cases: Vec<(u32, Option<Value>)>,
    },
    /// `record`: the Canon product named, each field by its name.
    Record {
        product: String,
        fields: Vec<(String, Field)>,
    },
}

/// The decoders a module's externs need, in function order, with the
/// lookup that dedupes them.
#[derive(Default)]
pub(super) struct Decoders {
    pub(super) list: Vec<Decoder>,
    keys: HashMap<String, u32>,
}

impl Decoders {
    /// The core functions they take: a decoder and an encoder each.
    pub(super) fn funcs(&self) -> u32 {
        2 * self.list.len() as u32
    }

    /// The encoder writing a list parameter out in the WIT's layout,
    /// for a `list` whose elements don't already sit in Canon's slots;
    /// `None` for any other parameter, which passes as written.
    pub(super) fn param(
        &mut self,
        resolve: &Resolve,
        sizes: &SizeAlign,
        type_defs: &HashMap<String, TypeExpr>,
        wit: &Type,
        canon: &TypeExpr,
    ) -> Option<u32> {
        let mut t = wit;
        while let Type::Id(id) = t {
            match &resolve.types[*id].kind {
                TypeDefKind::Type(inner) => t = inner,
                TypeDefKind::List(_) => break,
                _ => return None,
            }
        }
        let n = self.root(resolve, sizes, type_defs, t, canon)?;
        matches!(self.list[n as usize], Decoder::List { .. }).then_some(n)
    }

    /// How `wit` reads into `canon`, registering every decoder it
    /// calls. `None` when the two don't line up.
    pub(super) fn value(
        &mut self,
        resolve: &Resolve,
        sizes: &SizeAlign,
        type_defs: &HashMap<String, TypeExpr>,
        wit: &Type,
        canon: &TypeExpr,
    ) -> Option<Value> {
        Walk {
            resolve,
            sizes,
            type_defs,
            out: self,
        }
        .value(wit, canon)
    }

    /// The decoder reading `wit` into `canon`, registered with every
    /// decoder it calls. `None` when the two don't line up or the WIT
    /// holds a shape Canon has no value for.
    pub(super) fn root(
        &mut self,
        resolve: &Resolve,
        sizes: &SizeAlign,
        type_defs: &HashMap<String, TypeExpr>,
        wit: &Type,
        canon: &TypeExpr,
    ) -> Option<u32> {
        match self.value(resolve, sizes, type_defs, wit, canon)? {
            Value::Decoder(n) => Some(n),
            _ => None,
        }
    }
}

/// Whether a WIT parameter has a Canon value that passes: a scalar
/// (not `char`, and not `f32`: Canon's `Float` is `f64`), a string, a
/// handle, or a list of values a decoder reads, which an encoder writes.
pub fn wit_param_passes(resolve: &Resolve, wit: &Type) -> bool {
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

/// Whether a binding's input passes as its WIT parameter: a shape
/// that passes as written, spelled by a Canon type that fits it.
pub(super) fn passes_as_written(
    resolve: &Resolve,
    sizes: &SizeAlign,
    type_defs: &HashMap<String, TypeExpr>,
    wit: &Type,
    canon: &TypeExpr,
) -> bool {
    let mut scratch = Decoders::default();
    let mut walk = Walk {
        resolve,
        sizes,
        type_defs,
        out: &mut scratch,
    };
    wit_param_passes(resolve, wit) && walk.value(wit, canon).is_some()
}

/// The canonical layout of every type `resolve` holds.
pub(super) fn sizes(resolve: &Resolve) -> SizeAlign {
    let mut sizes = SizeAlign::default();
    sizes
        .fill(resolve)
        .expect("a resolved WIT has a canonical layout");
    sizes
}

/// Whether `wit` comes back as one core value rather than through a
/// return area.
pub(super) fn flattens_to_one(resolve: &Resolve, wit: &Type) -> bool {
    let mut slot = [wit_parser::abi::WasmType::I32];
    resolve.push_flat(wit, &mut wit_parser::abi::FlatTypes::new(&mut slot))
}

struct Walk<'a> {
    resolve: &'a Resolve,
    sizes: &'a SizeAlign,
    type_defs: &'a HashMap<String, TypeExpr>,
    out: &'a mut Decoders,
}

impl Walk<'_> {
    fn value(&mut self, wit: &Type, canon: &TypeExpr) -> Option<Value> {
        use wasm_encoder::PrimitiveValType as P;
        if let Some(prim) = component::wit_prim(self.resolve, wit) {
            let fits = match (prim, resolves_to_scalar_prim(canon, self.type_defs)?) {
                (P::Bool, P::Bool) => true,
                (P::F32 | P::F64, P::F64) => true,
                (P::Bool | P::F32 | P::F64 | P::Char, _) => false,
                (_, int) => int == P::S64,
            };
            return fits.then_some(Value::Prim(prim));
        }
        let kind = match wit {
            Type::String => None,
            Type::Id(id) => Some(&self.resolve.types[*id].kind),
            _ => return None,
        };
        let key = format!("{wit:?} {}", crate::ast::type_expr_canonical(canon));
        if let Some(n) = self.out.keys.get(&key) {
            return Some(Value::Decoder(*n));
        }
        let decoder = match kind {
            None => resolves_to_string(canon, self.type_defs).then_some(Decoder::Pair)?,
            Some(TypeDefKind::Type(inner)) => return self.value(inner, canon),
            // A one-field record is its field, which bindgen names in
            // its place (`RowResult = RowResultValues`).
            Some(TypeDefKind::Record(r))
                if r.fields.len() == 1
                    && !matches!(
                        resolve_alias_structural(canon, self.type_defs),
                        TypeExpr::Product { .. }
                    ) =>
            {
                return self.value(&r.fields[0].ty, canon);
            }
            Some(TypeDefKind::Handle(_)) => {
                let handle = resolve_alias_terminal_name(&named_type_name(canon)?, self.type_defs);
                return (handle == "Handle").then_some(Value::Handle);
            }
            Some(kind) => self.compound(kind, canon)?,
        };
        let n = self.out.list.len() as u32;
        self.out.list.push(decoder);
        self.out.keys.insert(key, n);
        Some(Value::Decoder(n))
    }

    fn compound(&mut self, kind: &TypeDefKind, canon: &TypeExpr) -> Option<Decoder> {
        let structural = resolve_alias_structural(canon, self.type_defs);
        let generics = |name: &str| match structural {
            TypeExpr::Named {
                name: n, generics, ..
            } if n == name => Some(generics.clone()),
            _ => None,
        };
        match kind {
            TypeDefKind::List(elem) => {
                let [canon_elem] = generics("List")?.try_into().ok()?;
                let value = self.value(elem, &canon_elem)?;
                let stride = self.sizes.size(elem).size_wasm32() as u32;
                let slot_shaped = match &value {
                    Value::Prim(p) => prim_size_align(*p).0 == 8,
                    Value::Decoder(n) => matches!(self.out.list[*n as usize], Decoder::Pair),
                    Value::Handle => false,
                };
                Some(if slot_shaped {
                    Decoder::Pair
                } else {
                    Decoder::List {
                        elem: value,
                        stride,
                    }
                })
            }
            TypeDefKind::Option(some) => {
                let [canon_some] = generics("Option")?.try_into().ok()?;
                let value = self.value(some, &canon_some)?;
                Some(Decoder::Union {
                    disc: Int::U8,
                    payload: self.payload_offset(Int::U8, [Some(some)]),
                    cases: vec![(0, None), (1, Some(value))],
                })
            }
            TypeDefKind::Result(r) => {
                // A refusal that says nothing is a value that is missing.
                let bare = generics("Option").filter(|_| r.err.is_none());
                let canon = bare.or_else(|| generics("Result"))?;
                let ok = self.arm(r.ok.as_ref(), &canon[0])?;
                let err = match &r.err {
                    Some(err) => self.arm(Some(err), canon.get(1)?)?,
                    None => None,
                };
                Some(Decoder::Union {
                    disc: Int::U8,
                    payload: self.payload_offset(Int::U8, [r.ok.as_ref(), r.err.as_ref()]),
                    cases: vec![(1, ok), (0, err)],
                })
            }
            TypeDefKind::Record(r) => {
                let product = resolve_alias_terminal_name(&named_type_name(canon)?, self.type_defs);
                let TypeExpr::Product { fields, .. } = self.type_defs.get(&product)? else {
                    return None;
                };
                let names: Vec<String> = fields.iter().filter_map(named_type_name).collect();
                let offsets = self.sizes.field_offsets(r.fields.iter().map(|f| &f.ty));
                let mut out = Vec::new();
                for (field, (offset, ty)) in r.fields.iter().zip(offsets) {
                    let name = member(&names, &field.name)?.clone();
                    let value = self.value(ty, &named(&name))?;
                    let offset = offset.size_wasm32() as u32;
                    out.push((name, Field { offset, value }));
                }
                Some(Decoder::Record {
                    product,
                    fields: out,
                })
            }
            // A `tuple` whose parts share one type is a named `T^N`, its
            // components `1` … `N` laid out like a record's fields; one of
            // different types is a product, each part the field that takes it.
            TypeDefKind::Tuple(t) => {
                let product = resolve_alias_terminal_name(&named_type_name(canon)?, self.type_defs);
                let mut fields: Vec<(String, TypeExpr)> = match self.type_defs.get(&product)? {
                    TypeExpr::Repeat { ty, count, .. } => {
                        let each = (1..=*count as usize).map(|i| (i.to_string(), (**ty).clone()));
                        each.collect()
                    }
                    TypeExpr::Product { fields, .. } => {
                        let named = |f: &TypeExpr| Some((named_type_name(f)?, f.clone()));
                        fields.iter().filter_map(named).collect()
                    }
                    _ => return None,
                };
                if fields.len() != t.types.len() {
                    return None;
                }
                let offsets = self.sizes.field_offsets(t.types.iter());
                let mut out = Vec::new();
                for (offset, wit) in offsets {
                    let taken = (0..fields.len())
                        .find_map(|i| Some((i, self.value(wit, &fields[i].1)?)));
                    let (i, value) = taken?;
                    let offset = offset.size_wasm32() as u32;
                    out.push((fields.remove(i).0, Field { offset, value }));
                }
                Some(Decoder::Record {
                    product,
                    fields: out,
                })
            }
            TypeDefKind::Variant(v) => {
                let cases = v.cases.iter().map(|c| (c.name.as_str(), c.ty.as_ref()));
                let payload = self.payload_offset(v.tag(), v.cases.iter().map(|c| c.ty.as_ref()));
                self.union(canon, cases, v.tag(), payload)
            }
            TypeDefKind::Enum(e) => {
                let cases = e.cases.iter().map(|c| (c.name.as_str(), None));
                self.union(canon, cases, e.tag(), 0)
            }
            _ => None,
        }
    }

    /// A `result` arm: its payload, or nothing where the WIT has none
    /// and the Canon arm is `Unit`.
    fn arm(&mut self, wit: Option<&Type>, canon: &TypeExpr) -> Option<Option<Value>> {
        match wit {
            Some(t) => self.value(t, canon).map(Some),
            None => (resolve_alias_terminal_name(&named_type_name(canon)?, self.type_defs)
                == "Unit")
                .then_some(None),
        }
    }

    /// A `variant` or `enum` into the Canon union bindgen declared for
    /// it: case `c` is the variant `<C>`, tagged by its place in
    /// the union's alphabetical order.
    fn union<'c>(
        &mut self,
        canon: &TypeExpr,
        cases: impl Iterator<Item = (&'c str, Option<&'c Type>)>,
        disc: Int,
        payload: u32,
    ) -> Option<Decoder> {
        let union = resolve_alias_terminal_name(&named_type_name(canon)?, self.type_defs);
        let TypeExpr::Union { variants, .. } = self.type_defs.get(&union)? else {
            return None;
        };
        let mut names: Vec<String> = variants.iter().filter_map(named_type_name).collect();
        names.sort();
        let mut out = Vec::new();
        for (case, ty) in cases {
            let name = member(&names, case)?;
            let tag = names.iter().position(|n| n == name)? as u32;
            let value = match ty {
                Some(t) => Some(self.value(t, &named(name))?),
                None => None,
            };
            out.push((tag, value));
        }
        Some(Decoder::Union {
            disc,
            payload,
            cases: out,
        })
    }

    fn payload_offset<'t>(
        &self,
        disc: Int,
        cases: impl IntoIterator<Item = Option<&'t Type>>,
    ) -> u32 {
        self.sizes.payload_offset(disc, cases).size_wasm32() as u32
    }
}

fn named(name: &str) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: vec![],
        span: Default::default(),
    }
}

/// How a decoded value sits on the stack and in a Canon slot.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Repr {
    I32,
    I64,
    F64,
    Pair,
}

impl Repr {
    fn size(self) -> u32 {
        if self == Repr::I32 {
            4
        } else {
            8
        }
    }
}

// Locals of a decoder body; 0 is the source address.
pub(super) const SRC: u32 = 0;
pub(super) const DST: u32 = 1;
pub(super) const I: u32 = 2;
pub(super) const N: u32 = 3;
pub(super) const A: u32 = 4;
pub(super) const B: u32 = 5;
pub(super) const ELEM_SRC: u32 = 6;
pub(super) const ELEM_DST: u32 = 7;

impl WasmGen<'_> {
    /// What a decoded result is to the code reading it: an `Option` or
    /// `Result` keeps its payloads' names, so `?` and dispatch type
    /// them; a product or union is its own name, past the binding's
    /// mint (`SystemClockNow = Instant`).
    pub(super) fn decoded_surface_ty(&self, canon: &TypeExpr, repr: Ty) -> Ty {
        match resolve_alias_structural(canon, &self.type_defs) {
            TypeExpr::Named { name, generics, .. }
                if matches!(name.as_str(), "Option" | "Result") && !generics.is_empty() =>
            {
                let payload = |g: &TypeExpr| named_type_name(g).unwrap_or_default();
                Ty::NamedPtrOf(
                    name.clone(),
                    payload(&generics[0]),
                    payload(&generics[generics.len() - 1]),
                )
            }
            _ => match repr {
                Ty::NamedPtr(n) => Ty::NamedPtr(resolve_alias_terminal_name(&n, &self.type_defs)),
                other => other,
            },
        }
    }

    fn decoder_results(&self, n: u32) -> &'static [ValType] {
        match self.decoders.list[n as usize] {
            Decoder::Pair | Decoder::List { .. } => &[ValType::I32, ValType::I32],
            _ => &[ValType::I32],
        }
    }

    pub(super) fn repr(&self, value: &Value) -> Repr {
        use wasm_encoder::PrimitiveValType as P;
        match value {
            Value::Prim(P::Bool) | Value::Handle => Repr::I32,
            Value::Prim(P::F32 | P::F64) => Repr::F64,
            Value::Prim(_) => Repr::I64,
            Value::Decoder(n) if self.decoder_results(*n).len() == 2 => Repr::Pair,
            Value::Decoder(_) => Repr::I32,
        }
    }

    /// The core type index of each decoder, then of each encoder, in
    /// function order; registered before the type section is written.
    /// An encoder takes a list's `(ptr, len)` and returns its encoded
    /// pair, or takes a Canon struct and the address it writes to.
    pub(super) fn decoder_types(&mut self) -> Vec<u32> {
        let n = self.decoders.list.len() as u32;
        let decoders: Vec<u32> = (0..n)
            .map(|n| {
                let results = self.decoder_results(n);
                self.get_or_add_wasm_type(&[ValType::I32], results)
            })
            .collect();
        let encoders: Vec<u32> = (0..n)
            .map(|n| {
                let pair = self.decoder_results(n).len() == 2;
                let results: &[ValType] = if pair { &[ValType::I32; 2] } else { &[] };
                self.get_or_add_wasm_type(&[ValType::I32; 2], results)
            })
            .collect();
        decoders.into_iter().chain(encoders).collect()
    }

    /// Calls decoder `n` on the return area in `src`, leaving the Canon
    /// value.
    pub(super) fn emit_decode(&self, n: u32, src: u32, f: &mut Function) {
        f.instruction(&Instruction::LocalGet(src));
        f.instruction(&Instruction::Call(self.fn_decoders + n));
    }

    /// The encoder of list `n`: from the Canon `(ptr, len)` on the
    /// stack to the list in the WIT's layout.
    pub(super) fn encoder(&self, n: u32) -> u32 {
        self.fn_decoders + self.decoders.list.len() as u32 + n
    }

    /// Pushes the value at `addr + offset`, in Canon's repr.
    pub(super) fn emit_value(&self, value: &Value, addr: u32, offset: u32, f: &mut Function) {
        f.instruction(&Instruction::LocalGet(addr));
        match value {
            Value::Prim(wasm_encoder::PrimitiveValType::Bool) => {
                f.instruction(&Instruction::I32Load8U(mem_arg(offset as u64, 0)));
            }
            Value::Prim(p) => emit_prim_load_widen(f, *p, offset as u64),
            Value::Handle => {
                f.instruction(&Instruction::I32Load(mem_arg(offset as u64, 2)));
            }
            Value::Decoder(n) => {
                f.instruction(&Instruction::I32Const(offset as i32));
                f.instruction(&Instruction::I32Add);
                f.instruction(&Instruction::Call(self.fn_decoders + n));
            }
        }
    }

    /// Stores the value at `src + from` into `dst + to`. A list slot
    /// (`slot`) is 8 bytes whatever the value, an i32 zero-extended.
    #[allow(clippy::too_many_arguments)]
    fn emit_copy(
        &self,
        value: &Value,
        src: u32,
        from: u32,
        dst: u32,
        to: u32,
        slot: bool,
        f: &mut Function,
    ) {
        let to = to as u64;
        match self.repr(value) {
            Repr::Pair => {
                self.emit_value(value, src, from, f);
                f.instruction(&Instruction::LocalSet(B));
                f.instruction(&Instruction::LocalSet(A));
                for (local, off) in [(A, to), (B, to + 4)] {
                    f.instruction(&Instruction::LocalGet(dst));
                    f.instruction(&Instruction::LocalGet(local));
                    f.instruction(&Instruction::I32Store(mem_arg(off, 2)));
                }
            }
            repr => {
                f.instruction(&Instruction::LocalGet(dst));
                self.emit_value(value, src, from, f);
                if repr == Repr::I32 && slot {
                    f.instruction(&Instruction::I64ExtendI32U);
                }
                f.instruction(&match repr {
                    Repr::I32 if !slot => Instruction::I32Store(mem_arg(to, 2)),
                    Repr::F64 => Instruction::F64Store(mem_arg(to, 3)),
                    _ => Instruction::I64Store(mem_arg(to, 3)),
                });
            }
        }
    }

    fn emit_alloc_dst(&self, size: u32, f: &mut Function) {
        f.instruction(&Instruction::I32Const(size as i32));
        f.instruction(&Instruction::Call(self.fn_alloc));
        f.instruction(&Instruction::LocalSet(DST));
    }

    /// One body per decoder, then one per encoder, in function order.
    pub(super) fn build_decoders(&self) -> Vec<Function> {
        let decoders = self.decoders.list.iter().map(|d| self.build_decoder(d));
        let encoders = self.decoders.list.iter().map(|d| self.build_encoder(d));
        decoders.chain(encoders).collect()
    }

    /// Stores the Canon value at `src + from` into the WIT layout at
    /// `dst + to`. A list slot (`slot`) holds an i32 zero-extended,
    /// which its low four bytes read back.
    pub(super) fn emit_store(
        &self,
        value: &Value,
        src: u32,
        from: u32,
        dst: u32,
        to: u32,
        f: &mut Function,
    ) {
        use wasm_encoder::PrimitiveValType as P;
        let (from, to) = (from as u64, to as u64);
        let load_i32 = |f: &mut Function, off: u64| {
            f.instruction(&Instruction::LocalGet(src));
            f.instruction(&Instruction::I32Load(mem_arg(off, 2)));
        };
        match value {
            Value::Decoder(n) if self.repr(value) == Repr::Pair => {
                load_i32(f, from);
                load_i32(f, from + 4);
                if matches!(self.decoders.list[*n as usize], Decoder::List { .. }) {
                    f.instruction(&Instruction::Call(self.encoder(*n)));
                }
                f.instruction(&Instruction::LocalSet(B));
                f.instruction(&Instruction::LocalSet(A));
                for (local, off) in [(A, to), (B, to + 4)] {
                    f.instruction(&Instruction::LocalGet(dst));
                    f.instruction(&Instruction::LocalGet(local));
                    f.instruction(&Instruction::I32Store(mem_arg(off, 2)));
                }
            }
            Value::Decoder(n) => {
                load_i32(f, from);
                f.instruction(&Instruction::LocalGet(dst));
                f.instruction(&Instruction::I32Const(to as i32));
                f.instruction(&Instruction::I32Add);
                f.instruction(&Instruction::Call(self.encoder(*n)));
            }
            Value::Handle | Value::Prim(P::Bool) => {
                f.instruction(&Instruction::LocalGet(dst));
                load_i32(f, from);
                f.instruction(&match value {
                    Value::Handle => Instruction::I32Store(mem_arg(to, 2)),
                    _ => Instruction::I32Store8(mem_arg(to, 0)),
                });
            }
            Value::Prim(p) => {
                f.instruction(&Instruction::LocalGet(dst));
                f.instruction(&Instruction::LocalGet(src));
                if matches!(p, P::F32 | P::F64) {
                    f.instruction(&Instruction::F64Load(mem_arg(from, 3)));
                } else {
                    f.instruction(&Instruction::I64Load(mem_arg(from, 3)));
                }
                if *p == P::F32 {
                    f.instruction(&Instruction::F32DemoteF64);
                }
                f.instruction(&match p {
                    P::F32 => Instruction::F32Store(mem_arg(to, 2)),
                    P::F64 => Instruction::F64Store(mem_arg(to, 3)),
                    P::U8 | P::S8 => Instruction::I64Store8(mem_arg(to, 0)),
                    P::U16 | P::S16 => Instruction::I64Store16(mem_arg(to, 1)),
                    P::U32 | P::S32 => Instruction::I64Store32(mem_arg(to, 2)),
                    _ => Instruction::I64Store(mem_arg(to, 3)),
                });
            }
        }
    }

    /// The encoder of a decoder's shape: the same pairing, written the
    /// other way.
    fn build_encoder(&self, decoder: &Decoder) -> Function {
        let mut f = Function::new([(6, ValType::I32)]);
        let f_ = &mut f;
        match decoder {
            Decoder::Pair => {
                f_.instruction(&Instruction::LocalGet(0));
                f_.instruction(&Instruction::LocalGet(1));
            }
            Decoder::List { elem, stride } => {
                f_.instruction(&Instruction::LocalGet(0));
                f_.instruction(&Instruction::LocalSet(ELEM_SRC));
                f_.instruction(&Instruction::LocalGet(1));
                f_.instruction(&Instruction::LocalTee(N));
                f_.instruction(&Instruction::I32Const(*stride as i32));
                f_.instruction(&Instruction::I32Mul);
                f_.instruction(&Instruction::Call(self.fn_alloc));
                f_.instruction(&Instruction::LocalTee(DST));
                f_.instruction(&Instruction::LocalSet(ELEM_DST));
                f_.instruction(&Instruction::Block(BlockType::Empty));
                f_.instruction(&Instruction::Loop(BlockType::Empty));
                f_.instruction(&Instruction::LocalGet(I));
                f_.instruction(&Instruction::LocalGet(N));
                f_.instruction(&Instruction::I32GeU);
                f_.instruction(&Instruction::BrIf(1));
                self.emit_store(elem, ELEM_SRC, 0, ELEM_DST, 0, f_);
                for (local, step) in [(ELEM_SRC, 8), (ELEM_DST, *stride as i32), (I, 1)] {
                    f_.instruction(&Instruction::LocalGet(local));
                    f_.instruction(&Instruction::I32Const(step));
                    f_.instruction(&Instruction::I32Add);
                    f_.instruction(&Instruction::LocalSet(local));
                }
                f_.instruction(&Instruction::Br(0));
                f_.instruction(&Instruction::End);
                f_.instruction(&Instruction::End);
                f_.instruction(&Instruction::LocalGet(DST));
                f_.instruction(&Instruction::LocalGet(N));
            }
            Decoder::Union {
                disc,
                payload,
                cases,
            } => {
                f_.instruction(&Instruction::LocalGet(SRC));
                f_.instruction(&Instruction::I32Load(mem_arg(0, 2)));
                f_.instruction(&Instruction::LocalSet(I));
                for (d, (tag, value)) in cases.iter().enumerate() {
                    f_.instruction(&Instruction::LocalGet(I));
                    f_.instruction(&Instruction::I32Const(*tag as i32));
                    f_.instruction(&Instruction::I32Eq);
                    f_.instruction(&Instruction::If(BlockType::Empty));
                    f_.instruction(&Instruction::LocalGet(DST));
                    f_.instruction(&Instruction::I32Const(d as i32));
                    f_.instruction(&match disc {
                        Int::U8 => Instruction::I32Store8(mem_arg(0, 0)),
                        Int::U16 => Instruction::I32Store16(mem_arg(0, 1)),
                        _ => Instruction::I32Store(mem_arg(0, 2)),
                    });
                    if let Some(value) = value {
                        self.emit_store(value, SRC, 4, DST, *payload, f_);
                    }
                    f_.instruction(&Instruction::End);
                }
            }
            Decoder::Record { product, fields } => {
                let layout = self.product_field_layout(product);
                for (name, field) in fields {
                    let Some((_, _, from)) = layout.iter().find(|(n, _, _)| n == name) else {
                        continue;
                    };
                    self.emit_store(&field.value, SRC, *from, DST, field.offset, f_);
                }
            }
        }
        f.instruction(&Instruction::End);
        f
    }

    fn build_decoder(&self, decoder: &Decoder) -> Function {
        let mut f = Function::new([(7, ValType::I32)]);
        let f_ = &mut f;
        match decoder {
            Decoder::Pair => {
                for off in [0, 4] {
                    f_.instruction(&Instruction::LocalGet(SRC));
                    f_.instruction(&Instruction::I32Load(mem_arg(off, 2)));
                }
            }
            Decoder::List { elem, stride } => {
                for (off, local) in [(0, ELEM_SRC), (4, N)] {
                    f_.instruction(&Instruction::LocalGet(SRC));
                    f_.instruction(&Instruction::I32Load(mem_arg(off, 2)));
                    f_.instruction(&Instruction::LocalSet(local));
                }
                f_.instruction(&Instruction::LocalGet(N));
                f_.instruction(&Instruction::I32Const(8));
                f_.instruction(&Instruction::I32Mul);
                f_.instruction(&Instruction::Call(self.fn_alloc));
                f_.instruction(&Instruction::LocalTee(DST));
                f_.instruction(&Instruction::LocalSet(ELEM_DST));
                f_.instruction(&Instruction::Block(BlockType::Empty));
                f_.instruction(&Instruction::Loop(BlockType::Empty));
                f_.instruction(&Instruction::LocalGet(I));
                f_.instruction(&Instruction::LocalGet(N));
                f_.instruction(&Instruction::I32GeU);
                f_.instruction(&Instruction::BrIf(1));
                self.emit_copy(elem, ELEM_SRC, 0, ELEM_DST, 0, true, f_);
                for (local, step) in [(ELEM_SRC, *stride as i32), (ELEM_DST, 8), (I, 1)] {
                    f_.instruction(&Instruction::LocalGet(local));
                    f_.instruction(&Instruction::I32Const(step));
                    f_.instruction(&Instruction::I32Add);
                    f_.instruction(&Instruction::LocalSet(local));
                }
                f_.instruction(&Instruction::Br(0));
                f_.instruction(&Instruction::End);
                f_.instruction(&Instruction::End);
                f_.instruction(&Instruction::LocalGet(DST));
                f_.instruction(&Instruction::LocalGet(N));
            }
            Decoder::Union {
                disc,
                payload,
                cases,
            } => {
                let widest = cases
                    .iter()
                    .filter_map(|(_, v)| v.as_ref().map(|v| self.repr(v).size()))
                    .max()
                    .unwrap_or(0);
                self.emit_alloc_dst((4 + widest).max(8), f_);
                f_.instruction(&Instruction::LocalGet(SRC));
                f_.instruction(&match disc {
                    Int::U8 => Instruction::I32Load8U(mem_arg(0, 0)),
                    Int::U16 => Instruction::I32Load16U(mem_arg(0, 1)),
                    _ => Instruction::I32Load(mem_arg(0, 2)),
                });
                f_.instruction(&Instruction::LocalSet(I));
                for (d, (tag, value)) in cases.iter().enumerate() {
                    f_.instruction(&Instruction::LocalGet(I));
                    f_.instruction(&Instruction::I32Const(d as i32));
                    f_.instruction(&Instruction::I32Eq);
                    f_.instruction(&Instruction::If(BlockType::Empty));
                    f_.instruction(&Instruction::LocalGet(DST));
                    f_.instruction(&Instruction::I32Const(*tag as i32));
                    f_.instruction(&Instruction::I32Store(mem_arg(0, 2)));
                    if let Some(value) = value {
                        self.emit_copy(value, SRC, *payload, DST, 4, false, f_);
                    }
                    f_.instruction(&Instruction::End);
                }
                f_.instruction(&Instruction::LocalGet(DST));
            }
            Decoder::Record { product, fields } => {
                let layout = self.product_field_layout(product);
                let size: u32 = layout.iter().map(|(_, repr, _)| repr_byte_size(repr)).sum();
                self.emit_alloc_dst(size.max(4), f_);
                for (name, field) in fields {
                    let Some((_, _, to)) = layout.iter().find(|(n, _, _)| n == name) else {
                        continue;
                    };
                    self.emit_copy(&field.value, SRC, field.offset, DST, *to, false, f_);
                }
                f_.instruction(&Instruction::LocalGet(DST));
            }
        }
        f.instruction(&Instruction::End);
        f
    }
}

/// The member bindgen declared for the WIT field or case `wit`: its
/// PascalCase name, matched with any module qualifier dropped — a name
/// another module also declares is spelled qualified
/// (`sqlite.spin.sqlite.sqlite.value.Blob`).
fn member<'n>(names: &'n [String], wit: &str) -> Option<&'n String> {
    let want = crate::bindgen::naming::kebab_to_type(wit);
    names.iter().find(|name| {
        let bare = name.rsplit('.').next().unwrap_or(name);
        bare == want || crate::syntax::written(bare) == want
    })
}
