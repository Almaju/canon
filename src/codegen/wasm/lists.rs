//! List vocabulary lowered inline: `Folded` over a list, with the lambda compiled in the loop.
use super::mem_arg;
use super::*;

impl<'m> WasmGen<'m> {
    /// The reserved `(i32,i32,i32) -> (i32,i32,i32)` block type that
    /// carries the `(src, dst, remaining)` trio through the
    /// fold and stream loops.
    pub(super) fn list_loop_trio_ty(&self) -> u32 {
        self.user_type_map
            .get(&(
                vec![ValType::I32, ValType::I32, ValType::I32],
                vec![ValType::I32, ValType::I32, ValType::I32],
            ))
            .copied()
            // invariant: `compile()` reserves this (i32,i32,i32)->(i32,i32,i32)
            // loop type in `user_type_map` before any list loop is compiled.
            .expect("list-loop trio type reserved in compile()")
    }

    /// Loads the current list element (slot at `addr_scratch`) into the
    /// map-element locals per its repr: i64 slots into `map_elem_i64`,
    /// f64 slots into `map_elem_f64`, everything else — a `(ptr, len)`
    /// pair, or one pointer / `Bool` in the low half — into
    /// `map_elem_ptr`/`+1`.
    pub(super) fn bind_list_elem(&self, elem_repr: &Ty, scope: &LocalScope, f: &mut Function) {
        match elem_repr {
            Ty::I64 => {
                f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
                f.instruction(&Instruction::I64Load(mem_arg(0, 3)));
                f.instruction(&Instruction::LocalSet(scope.map_elem_i64()));
            }
            Ty::F64 => {
                f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
                f.instruction(&Instruction::F64Load(mem_arg(0, 3)));
                f.instruction(&Instruction::LocalSet(scope.map_elem_f64()));
            }
            _ => {
                f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
                f.instruction(&Instruction::I32Load(mem_arg(0, 2)));
                f.instruction(&Instruction::LocalSet(scope.map_elem_ptr()));
                f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
                f.instruction(&Instruction::I32Load(mem_arg(4, 2)));
                f.instruction(&Instruction::LocalSet(scope.map_elem_ptr() + 1));
            }
        }
    }

    /// The scope a list-lambda body compiles in: the parameter's whole
    /// alias chain bound to the element local for its repr.
    pub(super) fn lambda_elem_scope(
        &self,
        elem_name: &str,
        elem_repr: &Ty,
        scope: &LocalScope,
    ) -> LocalScope {
        let elem_local = match elem_repr {
            Ty::I64 => scope.map_elem_i64(),
            Ty::F64 => scope.map_elem_f64(),
            _ => scope.map_elem_ptr(),
        };
        let mut inner = LocalScope {
            vars: scope.vars.clone(),
            param_count: scope.param_count,
            arm_depth: scope.arm_depth,
        };
        for alias in self.collect_alias_chain(elem_name) {
            inner.vars.insert(alias, (elem_local, elem_repr.clone()));
        }
        inner
    }

    /// Identity fallback for a list transform whose argument shape
    /// isn't inlinable: compile-and-drop the args, pass the receiver's
    /// `(ptr, len)` through unchanged.
    pub(super) fn identity_list_fallback(
        &mut self,
        args: &[Expr],
        scope: &LocalScope,
        f: &mut Function,
    ) -> Ty {
        f.instruction(&Instruction::LocalSet(scope.tmp_i32())); // save len
        f.instruction(&Instruction::LocalSet(scope.alloc_ptr())); // save ptr
        for a in args {
            let ty = self.compile_expr(a, scope, f);
            self.drop_value(ty, f);
        }
        f.instruction(&Instruction::LocalGet(scope.alloc_ptr()));
        f.instruction(&Instruction::LocalGet(scope.tmp_i32()));
        Ty::List
    }

    /// The `(init, acc_name, elem_name, body)` of a fold argument —
    /// `init * lambda` in either order, the lambda taking one product
    /// parameter whose component naming the lambda's return type (or
    /// aliasing to it) is the accumulator and whose other component is
    /// the element. `None` when the argument has any other shape.
    pub(super) fn inline_fold_lambda<'e>(
        &self,
        args: &'e [Expr],
    ) -> Option<(&'e Expr, String, String, Block)> {
        let parts: &[Expr] = match args {
            [Expr::ProductValue { fields, .. }] => fields,
            other => other,
        };
        if parts.len() != 2 {
            return None;
        }
        let (lambda, init) = match parts {
            [l @ Expr::Lambda { .. }, i] | [i, l @ Expr::Lambda { .. }] => (l, i),
            _ => return None,
        };
        let Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } = lambda
        else {
            return None;
        };
        let [param] = params.as_slice() else {
            return None;
        };
        let TypeExpr::Product { fields, .. } = &param.ty else {
            return None;
        };
        let [a, b] = fields.as_slice() else {
            return None;
        };
        let (a, b) = (named_type_name(a)?, named_type_name(b)?);
        let ret = named_type_name(return_ty)?;
        let is_acc = |n: &str| self.collect_alias_chain(n).contains(&ret);
        let (acc, elem) = if a == ret || (is_acc(&a) && !is_acc(&b)) {
            (a, b)
        } else {
            (b, a)
        };
        Some((init, acc, elem, body.clone()))
    }

    /// Store the value on the stack into the fold-accumulator locals
    /// for its repr; `bind_fold_acc` is the read side.
    pub(super) fn store_fold_acc(&self, ty: &Ty, scope: &LocalScope, f: &mut Function) {
        match ty {
            Ty::I64 => f.instruction(&Instruction::LocalSet(scope.fold_acc_i64())),
            Ty::F64 => f.instruction(&Instruction::LocalSet(scope.fold_acc_f64())),
            Ty::Str | Ty::NamedStr(_) | Ty::List => {
                f.instruction(&Instruction::LocalSet(scope.fold_acc_ptr() + 1));
                f.instruction(&Instruction::LocalSet(scope.fold_acc_ptr()))
            }
            Ty::I32 | Ty::Ptr | Ty::NamedPtr(_) | Ty::NamedPtrOf(_, _, _) => {
                f.instruction(&Instruction::LocalSet(scope.fold_acc_ptr()))
            }
            Ty::Unit => f,
        };
    }

    /// Compiles `list.Folded(init * lambda)`: the accumulator lives in
    /// the dedicated `fold_acc_*` locals across iterations, the current
    /// element in the map-element locals, and the loop-carried
    /// `(src, _, remaining)` on the operand stack (reusing the
    /// trio block type with an unused middle slot) where the lambda body
    /// can't clobber it.
    pub(super) fn compile_list_fold(
        &mut self,
        init: &Expr,
        acc_name: &str,
        elem_name: &str,
        body: &Block,
        scope: &LocalScope,
        f: &mut Function,
    ) -> Ty {
        let trio = self.list_loop_trio_ty();
        let acc_repr = self.resolve_repr(acc_name);
        let elem_repr = self.resolve_repr(elem_name);

        // ── Setup. Stack: [src, len] ─────────────────────────────────
        // The initial accumulator is user code: compile it before
        // touching any scratch local, then park it in the fold locals.
        let init_ty = self.compile_expr(init, scope, f);
        self.store_fold_acc(&init_ty, scope, f);
        f.instruction(&Instruction::LocalSet(scope.tmp_i32())); // len
        f.instruction(&Instruction::LocalSet(scope.addr_scratch())); // src
        f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::LocalGet(scope.tmp_i32()));

        f.instruction(&Instruction::Block(BlockType::FunctionType(trio)));
        f.instruction(&Instruction::Loop(BlockType::FunctionType(trio)));
        // [src, 0, rem] — exit when rem == 0.
        f.instruction(&Instruction::LocalTee(scope.tmp_i32()));
        f.instruction(&Instruction::LocalGet(scope.tmp_i32()));
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::BrIf(1));
        f.instruction(&Instruction::LocalSet(scope.tmp_i32())); // rem
        f.instruction(&Instruction::Drop);
        f.instruction(&Instruction::LocalSet(scope.addr_scratch())); // src
        self.bind_list_elem(&elem_repr, scope, f);
        // Park the next iteration's state: [src + 8, 0, rem - 1].
        f.instruction(&Instruction::LocalGet(scope.addr_scratch()));
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::LocalGet(scope.tmp_i32()));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);

        // ── The lambda body ──────────────────────────────────────────
        // The element binds under its whole alias chain; the
        // accumulator under its exact name only, so an accumulator
        // newtype (`Total = Int`) never shadows an `Int` element.
        let mut inner = self.lambda_elem_scope(elem_name, &elem_repr, scope);
        let acc_local = match acc_repr {
            Ty::I64 => scope.fold_acc_i64(),
            Ty::F64 => scope.fold_acc_f64(),
            _ => scope.fold_acc_ptr(),
        };
        inner
            .vars
            .insert(acc_name.to_string(), (acc_local, acc_repr.clone()));
        let out_ty = self.compile_block_return(body, &inner, f);
        self.store_fold_acc(&out_ty, scope, f);
        f.instruction(&Instruction::Br(0));
        f.instruction(&Instruction::End); // loop
        f.instruction(&Instruction::End); // block

        // [src_f, 0, rem_f] → the accumulator.
        f.instruction(&Instruction::Drop);
        f.instruction(&Instruction::Drop);
        f.instruction(&Instruction::Drop);
        self.push_local(acc_local, &acc_repr, f);
        acc_repr
    }
}
