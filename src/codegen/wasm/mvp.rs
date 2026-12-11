//! Lowers a component's core module onto the async ABI every WASI 0.3
//! host runs by default.
//!
//! Codegen writes the program as straight-line code that blocks where it
//! waits: the entry is lifted `[async-lift-stackful]`, and stream and
//! future reads and writes are the synchronous builtins. Both are outside
//! the component model's async MVP (the 🚟 and 🚝 features), so a stock
//! host refuses the component. This pass rewrites the finished module:
//!
//! - each synchronous `[stream-read-N]` / `[stream-write-N]` /
//!   `[future-read-N]` / `[future-write-N]` import becomes its
//!   `[async-lower]` form, and every call to it goes through a wrapper
//!   that waits on the handle when the operation reports `BLOCKED`;
//! - the entry is lifted `[async-lift]` with a callback: the core
//!   function still runs the whole program (an async-typed export may
//!   block), then returns `EXIT`, so the callback is never reached.

use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, ImportSection, Instruction,
    TypeSection, ValType,
};
use wasmparser::{FuncType, Parser, Payload, TypeRef};

use super::mem_arg;

/// The value an async stream or future operation returns when it could
/// not complete yet.
const BLOCKED: i32 = -1;

const BLOCKING: [&str; 4] = [
    "[stream-read-",
    "[stream-write-",
    "[future-read-",
    "[future-write-",
];

const WAITABLE: [(&str, usize); 4] = [
    ("[waitable-set-new]", 0),
    ("[waitable-join]", 2),
    ("[waitable-set-wait]", 2),
    ("[waitable-set-drop]", 1),
];

struct Import {
    module: String,
    name: String,
    ty: TypeRef,
}

/// Rewrite `core` (see the module docs). A module with neither a
/// blocking builtin nor a stackful entry comes back unchanged.
pub(super) fn lower(core: &[u8]) -> Vec<u8> {
    let mut types: Vec<FuncType> = Vec::new();
    let mut imports: Vec<Import> = Vec::new();
    let mut defined = 0u32;
    let mut exports: Vec<(String, ExportKind, u32)> = Vec::new();
    for payload in Parser::new(0).parse_all(core) {
        match payload.expect("codegen emits a valid module") {
            Payload::TypeSection(s) => {
                types.extend(s.into_iter_err_on_gc_types().map(|t| t.expect("func type")))
            }
            Payload::ImportSection(s) => {
                for import in s.into_imports() {
                    let import = import.expect("import");
                    imports.push(Import {
                        module: import.module.to_string(),
                        name: import.name.to_string(),
                        ty: import.ty,
                    });
                }
            }
            Payload::FunctionSection(s) => defined = s.count(),
            Payload::ExportSection(s) => {
                for export in s {
                    let export = export.expect("export");
                    let kind = match export.kind {
                        wasmparser::ExternalKind::Func => ExportKind::Func,
                        wasmparser::ExternalKind::Memory => ExportKind::Memory,
                        wasmparser::ExternalKind::Global => ExportKind::Global,
                        wasmparser::ExternalKind::Table => ExportKind::Table,
                        _ => unreachable!("codegen exports functions, memory, globals, tables"),
                    };
                    exports.push((export.name.to_string(), kind, export.index));
                }
            }
            _ => {}
        }
    }

    let is_func = |i: &Import| matches!(i.ty, TypeRef::Func(_));
    let blocking: Vec<u32> = imports
        .iter()
        .filter(|i| is_func(i))
        .enumerate()
        .filter(|(_, i)| BLOCKING.iter().any(|p| i.name.starts_with(p)))
        .map(|(idx, _)| idx as u32)
        .collect();
    let entries: Vec<usize> = exports
        .iter()
        .enumerate()
        .filter(|(_, (name, _, _))| name.starts_with("[async-lift-stackful]"))
        .map(|(i, _)| i)
        .collect();
    if blocking.is_empty() && entries.is_empty() {
        return core.to_vec();
    }

    // Waitable intrinsics the wrappers need and the module lacks.
    let mut added: Vec<Import> = Vec::new();
    let wait_ty = types.len() as u32;
    let mut new_types: Vec<(Vec<ValType>, Vec<ValType>)> = Vec::new();
    if !blocking.is_empty() {
        for (name, arity) in WAITABLE {
            if !imports
                .iter()
                .any(|i| i.module == "$root" && i.name == name)
            {
                let params = vec![ValType::I32; arity];
                let results = match name {
                    "[waitable-set-new]" | "[waitable-set-wait]" => vec![ValType::I32],
                    _ => vec![],
                };
                let ty = wait_ty + new_types.len() as u32;
                new_types.push((params, results));
                added.push(Import {
                    module: "$root".to_string(),
                    name: name.to_string(),
                    ty: TypeRef::Func(ty),
                });
            }
        }
    }

    let imported = imports.iter().filter(|i| is_func(i)).count() as u32;
    let shift = added.len() as u32;
    let wrappers_start = imported + shift + defined;
    let func_index = |name: &str| -> u32 {
        imports
            .iter()
            .chain(&added)
            .filter(|i| is_func(i))
            .position(|i| i.module == "$root" && i.name == name)
            .expect("waitable intrinsic imported") as u32
    };
    let realloc = exports
        .iter()
        .find(|(name, _, _)| name == "cabi_realloc")
        .map(|(_, _, idx)| idx + shift);

    // Wrapper bodies, in the order their indices are handed out:
    // one per blocking import, then per entry the lift and its callback.
    let mut bodies: Vec<(u32, Function)> = Vec::new();
    let import_ty = |idx: u32| -> u32 {
        match imports.iter().filter(|i| is_func(i)).nth(idx as usize) {
            Some(Import {
                ty: TypeRef::Func(t),
                ..
            }) => *t,
            _ => unreachable!("a blocking import is a function"),
        }
    };
    for &import in &blocking {
        let ty_idx = import_ty(import);
        let arity = types[ty_idx as usize].params().len() as u32;
        let (r, set, event) = (arity, arity + 1, arity + 2);
        let mut f = Function::new([(3, ValType::I32)]);
        for p in 0..arity {
            f.instruction(&Instruction::LocalGet(p));
        }
        f.instruction(&Instruction::Call(import));
        f.instruction(&Instruction::LocalTee(r));
        f.instruction(&Instruction::I32Const(BLOCKED));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(wasm_encoder::BlockType::Empty));
        f.instruction(&Instruction::Call(func_index("[waitable-set-new]")));
        f.instruction(&Instruction::LocalSet(set));
        f.instruction(&Instruction::LocalGet(0));
        f.instruction(&Instruction::LocalGet(set));
        f.instruction(&Instruction::Call(func_index("[waitable-join]")));
        for v in [0, 0, 4, 8] {
            f.instruction(&Instruction::I32Const(v));
        }
        f.instruction(&Instruction::Call(
            realloc.expect("a module with streams exports cabi_realloc"),
        ));
        f.instruction(&Instruction::LocalSet(event));
        f.instruction(&Instruction::LocalGet(set));
        f.instruction(&Instruction::LocalGet(event));
        f.instruction(&Instruction::Call(func_index("[waitable-set-wait]")));
        f.instruction(&Instruction::Drop);
        f.instruction(&Instruction::LocalGet(event));
        f.instruction(&Instruction::I32Load(mem_arg(4, 2)));
        f.instruction(&Instruction::LocalSet(r));
        f.instruction(&Instruction::LocalGet(0));
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::Call(func_index("[waitable-join]")));
        f.instruction(&Instruction::LocalGet(set));
        f.instruction(&Instruction::Call(func_index("[waitable-set-drop]")));
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::LocalGet(r));
        f.instruction(&Instruction::End);
        bodies.push((ty_idx, f));
    }
    let callback_ty = wait_ty + new_types.len() as u32;
    if !entries.is_empty() {
        new_types.push((vec![ValType::I32; 3], vec![ValType::I32]));
    }
    let mut lifted_exports: Vec<(String, u32)> = Vec::new();
    for &e in &entries {
        let (name, _, idx) = &exports[e];
        let target = name.trim_start_matches("[async-lift-stackful]");
        let ty = &types[defined_type(core, *idx - imported) as usize];
        let params = ty.params().len() as u32;
        let lift_ty = wait_ty + new_types.len() as u32;
        new_types.push((
            ty.params().iter().map(|p| reencode_val(*p)).collect(),
            vec![ValType::I32],
        ));
        let mut f = Function::new([]);
        for p in 0..params {
            f.instruction(&Instruction::LocalGet(p));
        }
        f.instruction(&Instruction::Call(idx + shift));
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::End);
        let lift_idx = wrappers_start + bodies.len() as u32;
        bodies.push((lift_ty, f));
        let mut callback = Function::new([]);
        callback.instruction(&Instruction::I32Const(0));
        callback.instruction(&Instruction::End);
        let callback_idx = wrappers_start + bodies.len() as u32;
        bodies.push((callback_ty, callback));
        lifted_exports.push((format!("[async-lift]{target}"), lift_idx));
        lifted_exports.push((format!("[callback][async-lift]{target}"), callback_idx));
    }

    let mut lowering = Lowering {
        imports: &imports,
        added: &added,
        blocking: &blocking,
        imported,
        shift,
        wrappers_start,
        new_types: &new_types,
        bodies: &bodies,
        exports: &exports,
        entries: &entries,
        lifted_exports: &lifted_exports,
    };
    let mut module = wasm_encoder::Module::new();
    lowering
        .parse_core_module(&mut module, Parser::new(0), core)
        .expect("re-encode the core module");
    module.finish()
}

/// The type index of defined function `n` (0-based among definitions).
fn defined_type(core: &[u8], n: u32) -> u32 {
    for payload in Parser::new(0).parse_all(core) {
        if let Ok(Payload::FunctionSection(s)) = payload {
            return s
                .into_iter()
                .nth(n as usize)
                .expect("defined function")
                .expect("type index");
        }
    }
    unreachable!("a module with an entry has a function section")
}

fn reencode_val(v: wasmparser::ValType) -> ValType {
    match v {
        wasmparser::ValType::I32 => ValType::I32,
        wasmparser::ValType::I64 => ValType::I64,
        wasmparser::ValType::F32 => ValType::F32,
        wasmparser::ValType::F64 => ValType::F64,
        _ => unreachable!("an entry takes scalars"),
    }
}

struct Lowering<'a> {
    imports: &'a [Import],
    added: &'a [Import],
    blocking: &'a [u32],
    imported: u32,
    shift: u32,
    wrappers_start: u32,
    new_types: &'a [(Vec<ValType>, Vec<ValType>)],
    bodies: &'a [(u32, Function)],
    exports: &'a [(String, ExportKind, u32)],
    entries: &'a [usize],
    lifted_exports: &'a [(String, u32)],
}

impl Reencode for Lowering<'_> {
    type Error = std::convert::Infallible;

    fn function_index(&mut self, func: u32) -> Result<u32, reencode::Error<Self::Error>> {
        if let Some(k) = self.blocking.iter().position(|&b| b == func) {
            return Ok(self.wrappers_start + k as u32);
        }
        Ok(if func < self.imported {
            func
        } else {
            func + self.shift
        })
    }

    fn parse_type_section(
        &mut self,
        types: &mut TypeSection,
        section: wasmparser::TypeSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_type_section(self, types, section)?;
        for (params, results) in self.new_types {
            types
                .ty()
                .function(params.iter().copied(), results.iter().copied());
        }
        Ok(())
    }

    fn parse_import_section(
        &mut self,
        section: &mut ImportSection,
        _: wasmparser::ImportSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        let mut func = 0u32;
        for import in self.imports.iter().chain(self.added) {
            let mut name = import.name.clone();
            if let TypeRef::Func(_) = import.ty {
                if self.blocking.contains(&func) {
                    name = format!("[async-lower]{name}");
                }
                func += 1;
            }
            section.import(&import.module, &name, self.entity_type(import.ty)?);
        }
        Ok(())
    }

    fn parse_function_section(
        &mut self,
        functions: &mut FunctionSection,
        section: wasmparser::FunctionSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_function_section(self, functions, section)?;
        for (ty, _) in self.bodies {
            functions.function(*ty);
        }
        Ok(())
    }

    fn parse_export_section(
        &mut self,
        section: &mut ExportSection,
        _: wasmparser::ExportSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        for (i, (name, kind, idx)) in self.exports.iter().enumerate() {
            if self.entries.contains(&i) {
                continue;
            }
            let idx = match kind {
                ExportKind::Func => self.function_index(*idx)?,
                _ => *idx,
            };
            section.export(name, *kind, idx);
        }
        for (name, idx) in self.lifted_exports {
            section.export(name, ExportKind::Func, *idx);
        }
        Ok(())
    }

    fn parse_code_section(
        &mut self,
        code: &mut CodeSection,
        section: wasmparser::CodeSectionReader<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        reencode::utils::parse_code_section(self, code, section)?;
        for (_, body) in self.bodies {
            code.function(body);
        }
        Ok(())
    }
}
