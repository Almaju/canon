//! Turns a call in tail position into a `return_call`.
//!
//! Canon has no loops: walking an input is a recursion, and a recursion
//! that ends in a call still holds a frame per step. A `call` whose
//! results are what the function returns becomes `return_call`, so that
//! recursion runs in constant stack. Only calls to defined functions
//! whose results are the caller's are rewritten: those leave nothing
//! beneath them to return.

use std::collections::HashMap;

use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{CodeSection, Module};
use wasmparser::{FuncType, FunctionBody, Operator, Parser, Payload, TypeRef};

/// Rewrite every tail call in `core` (see the module docs).
pub(in crate::codegen) fn calls(core: &[u8]) -> Vec<u8> {
    let mut types: Vec<FuncType> = Vec::new();
    let mut funcs: Vec<u32> = Vec::new();
    let mut imported = 0u32;
    for payload in Parser::new(0).parse_all(core) {
        match payload.expect("codegen emits a valid module") {
            Payload::TypeSection(s) => {
                types.extend(s.into_iter_err_on_gc_types().map(|t| t.expect("func type")))
            }
            Payload::ImportSection(s) => {
                for import in s.into_imports() {
                    if let TypeRef::Func(ty) = import.expect("import").ty {
                        funcs.push(ty);
                        imported += 1;
                    }
                }
            }
            Payload::FunctionSection(s) => funcs.extend(s.into_iter().map(|t| t.expect("type"))),
            _ => {}
        }
    }
    let mut tail = Tail {
        types,
        funcs,
        imported,
        next: imported,
    };
    let mut module = Module::new();
    reencode::utils::parse_core_module(&mut tail, &mut module, Parser::new(0), core)
        .expect("reencode the core module");
    module.finish()
}

struct Tail {
    types: Vec<FuncType>,
    /// The type index of every function, imports first.
    funcs: Vec<u32>,
    imported: u32,
    /// The index of the function whose body is read next.
    next: u32,
}

impl Tail {
    fn results(&self, func: u32) -> &[wasmparser::ValType] {
        self.types[self.funcs[func as usize] as usize].results()
    }
}

impl Reencode for Tail {
    type Error = std::convert::Infallible;

    fn parse_function_body(
        &mut self,
        code: &mut CodeSection,
        func: FunctionBody<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        let caller = self.next;
        self.next += 1;
        let mut f = self.new_function_with_parsed_locals(&func)?;
        let ops = func
            .get_operators_reader()?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;

        // `ends[i]`: the `end` closing the `if` whose `else` is at `i`.
        let mut ends = vec![0; ops.len()];
        let mut open: Vec<Option<usize>> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            match op {
                Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::TryTable { .. } => open.push(None),
                Operator::Else => *open.last_mut().expect("else inside if") = Some(i),
                Operator::End => {
                    if let Some(Some(e)) = open.pop() {
                        ends[e] = i;
                    }
                }
                _ => {}
            }
        }

        for (i, op) in ops.iter().enumerate() {
            let op = match *op {
                Operator::Call { function_index }
                    if function_index >= self.imported
                        && self.results(function_index) == self.results(caller)
                        && returned(&ops, &ends, i, self.results(caller).len()) =>
                {
                    Operator::ReturnCall { function_index }
                }
                ref op => op.clone(),
            };
            f.instruction(&self.instruction(op)?);
        }
        code.function(&f);
        Ok(())
    }
}

/// Whether the `results` values the call at `call` leaves on the stack
/// are what the function returns. Codegen parks an arm's value in locals
/// and reads it back after the dispatch, so the walk follows `local.set`
/// and `local.get` of those values through the `end`s and `else`s that
/// lead to the function's end, and gives up on anything else.
fn returned(ops: &[Operator], ends: &[usize], call: usize, results: usize) -> bool {
    let mut stack: Vec<Option<usize>> = (0..results).map(Some).collect();
    let mut locals: HashMap<u32, Option<usize>> = HashMap::new();
    let mut i = call + 1;
    loop {
        match ops[i] {
            Operator::End if i + 1 < ops.len() => {}
            Operator::End | Operator::Return => {
                return stack.iter().copied().eq((0..results).map(Some));
            }
            Operator::Else => i = ends[i],
            Operator::LocalSet { local_index } => match stack.pop() {
                Some(value) => {
                    locals.insert(local_index, value);
                }
                None => return false,
            },
            Operator::LocalTee { local_index } => match stack.last() {
                Some(&value) => {
                    locals.insert(local_index, value);
                }
                None => return false,
            },
            Operator::LocalGet { local_index } => {
                stack.push(locals.get(&local_index).copied().flatten())
            }
            _ => return false,
        }
        i += 1;
    }
}
