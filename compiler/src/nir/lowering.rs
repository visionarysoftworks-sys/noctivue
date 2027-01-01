//! NIR lowering — convert HIR to NIR.

use crate::diagnostics::Span;
use crate::hir::items::{
    Function, Module, TraitImplMethod, TypedArm, TypedExpr, TypedLit, TypedPattern, TypedStmt,
};
use crate::hir::types::{Mode as HirMode, Ty};
use crate::nir::instr::{BitwiseOp, CmpOp, ConstValue, Instr};
use crate::nir::module::NirModule;
use crate::nir::types::{BlockId, FuncId, FuncSig, Mode, NirTy, ValueId};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
enum ScopeResource {
    Closure,
    Weak,
    Unowned,
}

fn scope_resource(ty: &Ty) -> Option<ScopeResource> {
    match ty {
        Ty::Fn(_, _) => Some(ScopeResource::Closure),
        Ty::Named(name, _) if name == "Weak" => Some(ScopeResource::Weak),
        Ty::Named(name, _) if name == "Unowned" => Some(ScopeResource::Unowned),
        _ => None,
    }
}

pub struct LoweringContext {
    pub module: NirModule,
    hir_functions: Vec<Function>,
    trait_impl_methods: Vec<TraitImplMethod>,
    current_func: Option<String>,
    current_block: Option<BlockId>,
    local_values: HashMap<String, ValueId>,
    const_values: HashMap<String, TypedExpr>,
    static_ids: HashMap<String, u64>,
    static_values: Vec<(u64, crate::hir::items::Static)>,
    addressed_locals: HashMap<String, ValueId>,
    func_infos: Vec<(String, FuncId, FuncSig)>,
    next_local_index: u32,
    enum_variants: HashMap<String, (String, u32)>,
    enum_variants_by_qualified: HashMap<(String, String), u32>,
    enum_payload_types_by_qualified: HashMap<(String, String), Vec<Ty>>,
    /// Mode tag applied to every type/signature this lowering produces.
    /// The single-IR invariant (NIR.md §2) is that lowering the same HIR
    /// under either mode yields the same instruction *shape* — mode may
    /// only affect memory-operation selection, never the instruction set.
    mode: Mode,
    /// Loop-exit target for `break`, set while lowering a loop body.
    /// Saved/restored around nesting (like typeck's `loop_depth`).
    loop_exit: Option<BlockId>,
    /// Loop-continue target for `continue`: the re-check header for
    /// `while`/`loop`, the increment block for `for`.
    loop_cont: Option<BlockId>,
    /// Deferred expressions registered in the active lexical statement
    /// scopes. Each scope runs its expressions in reverse order on exit.
    defer_scopes: Vec<Vec<TypedExpr>>,
    /// Runtime-managed handles created in each lexical statement scope.
    resource_scopes: Vec<Vec<(ValueId, ScopeResource)>>,
    /// Defer-scope depth outside each active loop, used by break/continue
    /// to run only the scopes being exited.
    loop_defer_depths: Vec<usize>,
    value_spans: HashMap<ValueId, Span>,
}

fn enum_expression_type(expr_type: &Ty, enum_name: &str) -> Ty {
    match expr_type {
        Ty::Unknown | Ty::Error => Ty::Named(enum_name.to_string(), Vec::new()),
        ty => ty.clone(),
    }
}

impl LoweringContext {
    pub fn new(module: Module) -> Self {
        let mut nir_module = NirModule::new();

        let mut enum_variants = HashMap::new();
        let mut enum_variants_by_qualified = HashMap::new();
        let mut enum_payload_types_by_qualified = HashMap::new();
        let mut const_values = HashMap::new();

        for s in &module.structs {
            nir_module.add_type_def(s.name.clone(), Ty::Named(s.name.clone(), vec![]));
            nir_module
                .struct_fields
                .insert(s.name.clone(), s.fields.clone());
            if s.repr_c {
                nir_module.repr_c_structs.insert(s.name.clone());
            }
        }
        for e in &module.enums {
            nir_module.add_type_def(e.name.clone(), Ty::Named(e.name.clone(), vec![]));
            for (i, (variant_name, payload_types)) in e.variants.iter().enumerate() {
                enum_variants.insert(variant_name.clone(), (e.name.clone(), i as u32));
                enum_variants_by_qualified.insert((e.name.clone(), variant_name.clone()), i as u32);
                enum_payload_types_by_qualified.insert(
                    (e.name.clone(), variant_name.clone()),
                    payload_types.clone(),
                );
            }
        }
        for t in &module.traits {
            nir_module.add_type_def(t.name.clone(), Ty::Named(t.name.clone(), vec![]));
        }
        for constant in &module.constants {
            const_values.insert(constant.name.clone(), constant.value.clone());
        }
        let static_values = module
            .statics
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, static_value)| (index as u64, static_value))
            .collect::<Vec<_>>();
        let static_ids = static_values
            .iter()
            .map(|(id, static_value)| (static_value.name.clone(), *id))
            .collect();

        LoweringContext {
            module: nir_module,
            hir_functions: module.functions,
            trait_impl_methods: module.trait_impl_methods,
            current_func: None,
            current_block: None,
            local_values: HashMap::new(),
            const_values,
            static_ids,
            static_values,
            addressed_locals: HashMap::new(),
            func_infos: Vec::new(),
            next_local_index: 0,
            enum_variants,
            enum_variants_by_qualified,
            enum_payload_types_by_qualified,
            mode: Mode::Native,
            loop_exit: None,
            loop_cont: None,
            defer_scopes: Vec::new(),
            resource_scopes: Vec::new(),
            loop_defer_depths: Vec::new(),
            value_spans: HashMap::new(),
        }
    }

    /// Lower under a different mode tag (used by the single-IR validation
    /// test; production lowering is always native until managed mode lands).
    pub fn with_mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// Append a finished block to the function currently being lowered.
    fn add_block_to_current_func(&mut self, block: crate::nir::module::Block) {
        if let Some(nir_func) = self
            .module
            .functions
            .iter_mut()
            .find(|f| f.name == self.current_func.clone().unwrap_or_default())
        {
            nir_func.add_block(block);
        }
    }

    fn enum_variant_tag(&self, enum_name: &str, variant: &str) -> Option<u32> {
        self.enum_variants_by_qualified
            .get(&(enum_name.to_string(), variant.to_string()))
            .copied()
            .or_else(|| {
                self.enum_variants
                    .get(variant)
                    .filter(|(owner, _)| owner == enum_name)
                    .map(|(_, tag)| *tag)
            })
    }

    /// Redirect emission after a control-flow split inside an expression.
    ///
    /// `current` is the block being built: it already holds the pre-split
    /// instructions plus its terminator (the branch). `next` is the fresh
    /// block where all *later* code must go (merge/continue point, still
    /// unterminated). Swaps their contents so `*current` becomes the next
    /// block (keeping `next`'s id), and appends the pre-split block (which
    /// keeps its original id, so existing branch targets and Phi
    /// `incoming` entries stay valid) to the current function.
    ///
    /// Without this, callers keep appending to the terminated pre-split
    /// block (executing post-branch code *before* the branch) while the
    /// merge block is left unterminated — the VM then either errors with
    /// `NoTerminator` or silently computes wrong values.
    fn split_current_block(
        &mut self,
        current: &mut crate::nir::module::Block,
        mut next: crate::nir::module::Block,
    ) {
        std::mem::swap(current, &mut next);
        self.add_block_to_current_func(next);
    }

    /// Allocate a fresh SSA value id.
    fn fresh_value(&mut self) -> ValueId {
        let id = ValueId(self.next_local_index);
        self.next_local_index += 1;
        id
    }

    /// Lower `&&`/`||` as short-circuiting control flow, mirroring
    /// `interp::eval_binop`'s special-cased And/Or evaluation exactly:
    /// `&&`'s right side is evaluated only when the left is `true`; `||`'s
    /// right side is evaluated only when the left is `false`. Both operands
    /// must be Bool — typeck emits a mismatch otherwise but still produces
    /// HIR, so a non-Bool operand here follows truthiness while the
    /// interpreter panics: that divergence is confined to ill-typed
    /// programs (see `CondBranch` truthiness vs interp strict-Bool panic).
    ///
    /// Shape (`is_and = true` shown; `is_and = false` swaps which branch
    /// short-circuits and what the short-circuit constant is):
    ///
    ///   current:  ...; l = <left>; cond_branch l -> eval_rhs | short
    ///   short:    short_const = const false; branch merge
    ///   eval_rhs: rv = <right>; branch merge
    ///   merge:    dst = phi [(short_const, short), (rv, eval_rhs)]; ...
    fn lower_short_circuit(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        is_and: bool,
        expr: &TypedExpr,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        let left_val = self.lower_expr(left, nir_block);

        let short_id = self.module.new_block_id();
        let eval_rhs_id = self.module.new_block_id();
        let merge_id = self.module.new_block_id();

        let dst = self.fresh_value();

        let mut short = crate::nir::module::Block::new(short_id);
        let short_const = self.fresh_value();
        short.add_instr(Instr::Const {
            dst: short_const,
            value: ConstValue::Bool(!is_and), // && short-circuits to false, || to true
            ty: NirTy::new(Ty::Bool, self.mode),
        });
        short.set_terminator(Instr::Branch { target: merge_id });
        self.add_block_to_current_func(short);

        let mut eval_rhs = crate::nir::module::Block::new(eval_rhs_id);
        let eval_rhs_entry = eval_rhs.id;
        let rhs_val = self.lower_expr(right, &mut eval_rhs);
        let eval_rhs_actual = eval_rhs.id;
        eval_rhs.set_terminator(Instr::Branch { target: merge_id });
        self.add_block_to_current_func(eval_rhs);

        // `&&`: true takes the eval_rhs branch, false short-circuits.
        // `||`: false takes the eval_rhs branch, true short-circuits.
        // The condition enters the original RHS block; the Phi uses the
        // final block after lowering, which may have split the RHS.
        let (then_block, else_block) = if is_and {
            (eval_rhs_entry, short_id)
        } else {
            (short_id, eval_rhs_entry)
        };
        nir_block.set_terminator(Instr::CondBranch {
            cond: left_val,
            then_block,
            else_block,
        });

        let mut merge = crate::nir::module::Block::new(merge_id);
        merge.add_instr(Instr::Phi {
            dst,
            incoming: vec![(short_const, short_id), (rhs_val, eval_rhs_actual)],
            ty: NirTy::new(expr.ty.clone(), self.mode),
        });
        self.split_current_block(nir_block, merge);
        dst
    }

    pub fn lower_module(mut self) -> NirModule {
        let functions: Vec<Function> = self
            .hir_functions
            .drain(..)
            .filter(|function| function.generic_params.is_empty())
            .collect();

        self.func_infos = functions
            .iter()
            .map(|f| {
                let params: Vec<NirTy> = f
                    .params
                    .iter()
                    .map(|p| NirTy::new(p.1.clone(), self.mode))
                    .collect();
                let ret_ty = NirTy::new(f.return_ty.clone(), self.mode);
                let sig = FuncSig::new(params, ret_ty, self.mode);
                let func_id = self.module.new_func_id();
                (f.name.clone(), func_id, sig)
            })
            .collect();

        for (name, func_id, sig) in &self.func_infos {
            let is_extern = functions
                .iter()
                .find(|func| &func.name == name)
                .is_some_and(|func| func.is_extern);
            let nir_func = crate::nir::module::NirFunction::new(
                *func_id,
                name.clone(),
                sig.clone(),
                name.clone(),
                is_extern,
            );
            let mut nir_func = nir_func;
            nir_func.is_exported = functions
                .iter()
                .find(|func| &func.name == name)
                .is_some_and(|func| func.is_exported);
            self.module.add_function(nir_func);
        }

        for func in functions {
            if !func.is_extern {
                self.lower_function_body(func);
            }
        }
        self.module
    }

    fn lower_function_body(&mut self, func: Function) {
        let name = func.name.clone();
        self.current_func = Some(name.clone());
        self.next_local_index = 0;
        self.value_spans.clear();

        let func_id = self
            .func_infos
            .iter()
            .find(|(n, _, _)| n == &name)
            .map(|(_, id, _)| *id)
            .unwrap_or(FuncId::UNRESOLVED);

        // Use the function's mode for all types in this function
        let func_mode = match func.mode {
            HirMode::Native => Mode::Native,
            HirMode::Managed => Mode::Managed,
        };
        let sig = self
            .func_infos
            .iter()
            .find(|(n, _, _)| n == &name)
            .map(|(_, _, s)| s.clone())
            .unwrap_or_else(|| {
                FuncSig::new(
                    vec![],
                    NirTy::new(func.return_ty.clone(), func_mode),
                    func_mode,
                )
            });

        let entry_block = self.module.new_block_id();
        let mut block = crate::nir::module::Block::new(entry_block);
        self.current_block = Some(entry_block);
        self.local_values.clear();
        self.addressed_locals.clear();

        for (i, (param_name, _)) in func.params.iter().enumerate() {
            let val = ValueId(self.next_local_index);
            self.next_local_index += 1;
            self.local_values.insert(param_name.clone(), val);
            block.params.push((val, sig.params[i].clone()));
        }

        if func.name == "main" {
            for (id, static_value) in self.static_values.clone() {
                let value = self.lower_expr(&static_value.value, &mut block);
                block.add_instr(Instr::StaticStore {
                    id,
                    src: value,
                    ty: NirTy::new(static_value.ty, self.mode),
                });
            }
        }

        let result = self.lower_stmts_with_result(&func.body, &sig.ret.inner, &mut block);

        if !block.has_terminator() {
            match result {
                Some(val) => block.set_terminator(Instr::Return { val: Some(val) }),
                None if matches!(sig.ret.inner, Ty::Unit) => {
                    block.set_terminator(Instr::Return { val: None })
                }
                None => block.set_terminator(Instr::Unreachable),
            }
        }

        if let Some(nir_func) = self.module.functions.iter_mut().find(|f| f.id == func_id) {
            nir_func.blocks.insert(0, block);
            nir_func.source_spans = self.value_spans.clone();
            // Splits inside the body swap block identities (see
            // `split_current_block`): the temp now at index 0 may hold a
            // merge block while the true entry sits elsewhere. The VM
            // starts at blocks[0], so rotate the true entry to the front.
            // (Ids travel with their content through swaps, so the entry
            // id always addresses the entry code.)
            if let Some(pos) = nir_func.blocks.iter().position(|b| b.id == entry_block) {
                nir_func.blocks.swap(0, pos);
            }
        }

        self.current_func = None;
        self.current_block = None;
    }

    fn lower_stmts(&mut self, stmts: &[TypedStmt], nir_block: &mut crate::nir::module::Block) {
        // Same value-threading and early-exit behavior as
        // `lower_stmts_with_result`; the value is just discarded (loop and
        // arm bodies don't produce one). In particular this stops the list
        // at `return`/`break`/`continue` instead of appending dead code
        // past a terminator.
        let _ = self.lower_stmts_with_result(stmts, &Ty::Unit, nir_block);
    }

    fn lower_stmts_with_result(
        &mut self,
        stmts: &[TypedStmt],
        result_ty: &Ty,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        self.defer_scopes.push(Vec::new());
        self.resource_scopes.push(Vec::new());
        // Mirrors the interpreter's eval_body value threading: every
        // statement updates the running value (non-value statements yield
        // Unit; previously the stale prior value leaked through, so a
        // trailing `let` returned whatever the previous expression was).
        // An explicit `return` ends the list: later statements are dead
        // (the interpreter aborts the body there too).
        let mut result = None;
        for (index, stmt) in stmts.iter().enumerate() {
            let stmt_result_ty = if index + 1 == stmts.len() {
                result_ty
            } else {
                &Ty::Unit
            };
            match &stmt.kind {
                crate::hir::items::TypedStmtKind::Expr(e) => {
                    result = Some(self.lower_expr(e, nir_block));
                }
                crate::hir::items::TypedStmtKind::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    result = self.lower_if_stmt(
                        condition,
                        then_body,
                        else_body,
                        stmt_result_ty,
                        nir_block,
                    );
                }
                crate::hir::items::TypedStmtKind::Match { scrutinee, arms } => {
                    let scrut_val = self.lower_expr(scrutinee, nir_block);
                    result =
                        self.lower_match(scrut_val, &scrutinee.ty, arms, stmt_result_ty, nir_block);
                }
                crate::hir::items::TypedStmtKind::Return(_) => {
                    self.lower_stmt(stmt, nir_block);
                    result = None;
                    break;
                }
                crate::hir::items::TypedStmtKind::Break(_)
                | crate::hir::items::TypedStmtKind::Continue => {
                    // Like `return`: control leaves; the rest of this list
                    // is dead (the interpreter aborts the body the same way).
                    self.lower_stmt(stmt, nir_block);
                    result = None;
                    break;
                }
                _ => {
                    self.lower_stmt(stmt, nir_block);
                    result = Some(self.unit_value(nir_block));
                }
            }
        }
        if !nir_block.has_terminator() {
            let scope_depth = self.defer_scopes.len() - 1;
            self.emit_defers_from(scope_depth, nir_block);
            if let Some(value) = result {
                self.emit_resource_retain(value, scope_resource(result_ty), nir_block);
            }
            self.emit_resource_cleanups_from(scope_depth, nir_block);
        }
        self.defer_scopes.pop();
        self.resource_scopes.pop();
        result
    }

    fn emit_defers_from(&mut self, scope_depth: usize, nir_block: &mut crate::nir::module::Block) {
        let deferred = self
            .defer_scopes
            .iter()
            .skip(scope_depth)
            .rev()
            .flat_map(|scope| scope.iter().rev().cloned())
            .collect::<Vec<_>>();
        for expression in deferred {
            self.lower_expr(&expression, nir_block);
        }
    }

    fn track_resource(&mut self, value: ValueId, ty: &Ty) {
        if let (Some(kind), Some(scope)) = (scope_resource(ty), self.resource_scopes.last_mut()) {
            scope.push((value, kind));
        }
    }

    fn emit_resource_retain(
        &self,
        value: ValueId,
        kind: Option<ScopeResource>,
        nir_block: &mut crate::nir::module::Block,
    ) {
        let instruction = match kind {
            Some(ScopeResource::Closure) => Some(Instr::ClosureRetain { closure: value }),
            Some(ScopeResource::Weak) => Some(Instr::WeakRetain { weak: value }),
            Some(ScopeResource::Unowned) => Some(Instr::UnownedRetain { unowned: value }),
            None => None,
        };
        if let Some(instruction) = instruction {
            nir_block.add_instr(instruction);
        }
    }

    fn emit_resource_cleanups_from(
        &self,
        scope_depth: usize,
        nir_block: &mut crate::nir::module::Block,
    ) {
        for scope in self.resource_scopes.iter().skip(scope_depth).rev() {
            for (value, kind) in scope.iter().rev() {
                let instruction = match kind {
                    ScopeResource::Closure => Instr::ClosureRelease { closure: *value },
                    ScopeResource::Weak => Instr::WeakRelease { weak: *value },
                    ScopeResource::Unowned => Instr::UnownedRelease { unowned: *value },
                };
                nir_block.add_instr(instruction);
            }
        }
    }

    /// A fresh Unit-valued register (statement-value fallback).
    fn unit_value(&mut self, nir_block: &mut crate::nir::module::Block) -> ValueId {
        let dst = self.fresh_value();
        nir_block.add_instr(Instr::Const {
            dst,
            value: ConstValue::Unit,
            ty: NirTy::new(Ty::Unit, self.mode),
        });
        dst
    }

    /// Fetch host-builtin call arg `idx`, or synthesize a zero-valued
    /// default (`""` for strings, `0` for ints) when the call site was
    /// already rejected by typeck (E0200) and only reaches lowering
    /// through HIR error recovery — never panic the backend.
    fn host_arg(
        &mut self,
        arg_vals: &[ValueId],
        idx: usize,
        is_string: bool,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        if let Some(v) = arg_vals.get(idx).copied() {
            return v;
        }
        let def = ValueId(self.next_local_index);
        self.next_local_index += 1;
        let (value, ty) = if is_string {
            (ConstValue::String(String::new()), Ty::String)
        } else {
            (ConstValue::Int(0), Ty::Int)
        };
        nir_block.add_instr(Instr::Const {
            dst: def,
            value,
            ty: NirTy::new(ty, self.mode),
        });
        def
    }

    /// Lower one Phase 5/M4 host-IO builtin call to its dedicated
    /// instruction (see `instr.rs`'s Host I/O section). Returns
    /// `Some(dst)` when `name` is a host builtin (the instruction is
    /// already emitted — Unit builtins additionally get the `Print`
    /// pattern's trailing `Const Unit`), `None` otherwise so the caller
    /// falls through to ordinary `Call` lowering.
    fn lower_host_builtin(
        &mut self,
        name: &str,
        arg_vals: &[ValueId],
        call_args: &[TypedExpr],
        result_ty: &Ty,
        dst: ValueId,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        let arg_vals = if crate::hir::types::builtin_requires_world(name) {
            arg_vals.get(1..).unwrap_or(&[])
        } else {
            arg_vals
        };
        // Statement-shaped (Unit) builtins share one epilogue: emit
        // the side effect, then bind `dst` to Unit. Takes `&mut Self`
        // explicitly so `host_arg` calls and emission can share the
        // borrow without fighting the closure captures.
        fn emit_unit(
            slf: &mut LoweringContext,
            instr: Instr,
            dst: ValueId,
            nb: &mut crate::nir::module::Block,
        ) -> Option<ValueId> {
            nb.add_instr(instr);
            nb.add_instr(Instr::Const {
                dst,
                value: ConstValue::Unit,
                ty: NirTy::new(Ty::Unit, slf.mode),
            });
            Some(dst)
        }
        if let Some((op, result_ty)) = crate::nir::instr::ByteBufferOp::from_builtin_name(name) {
            use crate::nir::instr::ByteBufferOp;
            let arity = match op {
                ByteBufferOp::Write { .. } => 2,
                ByteBufferOp::Patch { .. } => 3,
                _ => return None,
            };
            let args = (0..arity)
                .map(|index| self.host_arg(arg_vals, index, false, nir_block))
                .collect();
            nir_block.add_instr(Instr::ByteBuffer {
                dst,
                op,
                args,
                ty: NirTy::new(result_ty, self.mode),
            });
            return Some(dst);
        }
        match name {
            // ── Scalar subset (VM + native) ──────────────────────────
            "sleep_builtin" => {
                let ms = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::Sleep { ms }, dst, nir_block)
            }
            "exit_builtin" => {
                let code = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::ProcessExit { code }, dst, nir_block)
            }
            "args_builtin" => {
                nir_block.add_instr(Instr::ProcessArgs { dst });
                Some(dst)
            }
            "fs_exists" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::FsExists { dst, path });
                Some(dst)
            }
            "io_write" => {
                let src = self.host_arg(arg_vals, 0, true, nir_block);
                emit_unit(self, Instr::IoWrite { src }, dst, nir_block)
            }
            "io_writeln" => {
                let src = self.host_arg(arg_vals, 0, true, nir_block);
                emit_unit(self, Instr::IoWriteLn { src }, dst, nir_block)
            }
            "env_set_builtin" => {
                let n = self.host_arg(arg_vals, 0, true, nir_block);
                let v = self.host_arg(arg_vals, 1, true, nir_block);
                emit_unit(self, Instr::EnvSet { name: n, value: v }, dst, nir_block)
            }
            "log_emit_builtin" => {
                let level = self.host_arg(arg_vals, 0, true, nir_block);
                let message = self.host_arg(arg_vals, 1, true, nir_block);
                emit_unit(self, Instr::LogEmit { level, message }, dst, nir_block)
            }
            "http_server_register_route" => {
                let server = self.host_arg(arg_vals, 0, false, nir_block);
                let method = self.host_arg(arg_vals, 1, true, nir_block);
                let path = self.host_arg(arg_vals, 2, true, nir_block);
                let handler = self.host_arg(arg_vals, 3, true, nir_block);
                emit_unit(
                    self,
                    Instr::HttpServerRegister {
                        server,
                        method,
                        path,
                        handler,
                    },
                    dst,
                    nir_block,
                )
            }
            "http_server_shutdown" => {
                let server = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::HttpServerShutdown { server }, dst, nir_block)
            }
            // ── VM-only subset (aggregate returns) ───────────────────
            "http_send_builtin" => {
                let method = self.host_arg(arg_vals, 0, true, nir_block);
                let url = self.host_arg(arg_vals, 1, true, nir_block);
                // Headers are a List (no `ConstValue::List` exists for
                // the missing-arg default, so an Int placeholder stands
                // in — the VM shape-checks it into the same `Err` the
                // interpreter returns when the arg is absent).
                let headers = self.host_arg(arg_vals, 2, false, nir_block);
                let body = self.host_arg(arg_vals, 3, true, nir_block);
                nir_block.add_instr(Instr::HttpSend {
                    dst,
                    method,
                    url,
                    headers,
                    body,
                });
                Some(dst)
            }
            "http_server_listen" => {
                let port = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::HttpServerListen { dst, port });
                Some(dst)
            }
            "http_server_serve_loop" => {
                let server = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::HttpServerServeLoop { server }, dst, nir_block)
            }
            "db_open_builtin" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::DbOpen { dst, path });
                Some(dst)
            }
            "db_exec_builtin" => {
                let handle = self.host_arg(arg_vals, 0, false, nir_block);
                let sql = self.host_arg(arg_vals, 1, true, nir_block);
                let params = self.host_arg(arg_vals, 2, true, nir_block);
                nir_block.add_instr(Instr::DbExec {
                    dst,
                    handle,
                    sql,
                    params,
                });
                Some(dst)
            }
            "db_query_builtin" => {
                let handle = self.host_arg(arg_vals, 0, false, nir_block);
                let sql = self.host_arg(arg_vals, 1, true, nir_block);
                let params = self.host_arg(arg_vals, 2, true, nir_block);
                nir_block.add_instr(Instr::DbQuery {
                    dst,
                    handle,
                    sql,
                    params,
                });
                Some(dst)
            }
            "db_close_builtin" => {
                let handle = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::DbClose { dst, handle });
                Some(dst)
            }
            "fs_read_text" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::FsRead { dst, path });
                Some(dst)
            }
            "fs_write_text" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                let contents = self.host_arg(arg_vals, 1, true, nir_block);
                nir_block.add_instr(Instr::FsWrite {
                    dst,
                    path,
                    contents,
                });
                Some(dst)
            }
            "fs_read_bytes" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::FsReadBytes { dst, path });
                Some(dst)
            }
            "fs_write_bytes" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                let bytes = self.host_arg(arg_vals, 1, false, nir_block);
                nir_block.add_instr(Instr::FsWriteBytes { dst, path, bytes });
                Some(dst)
            }
            "fs_list_dir_builtin" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::FsListDir { dst, path });
                Some(dst)
            }
            "fs_modified_millis_builtin" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::FsModifiedMillis { dst, path });
                Some(dst)
            }
            "env_get_builtin" => {
                let n = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::EnvGet { dst, name: n });
                Some(dst)
            }
            "config_get_builtin" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                let key = self.host_arg(arg_vals, 1, true, nir_block);
                nir_block.add_instr(Instr::ConfigGet { dst, path, key });
                Some(dst)
            }
            "dotenv_load_builtin" => {
                let path = self.host_arg(arg_vals, 0, true, nir_block);
                nir_block.add_instr(Instr::DotenvLoad { dst, path });
                Some(dst)
            }
            "alloc_bytes_builtin" => {
                let bytes = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::RawAlloc {
                    dst,
                    bytes,
                    ty: NirTy::new(Ty::Named("Ptr".to_string(), vec![Ty::UInt8]), self.mode),
                });
                Some(dst)
            }
            "realloc_bytes_builtin" => {
                let ptr = self.host_arg(arg_vals, 0, false, nir_block);
                let bytes = self.host_arg(arg_vals, 1, false, nir_block);
                nir_block.add_instr(Instr::RawRealloc {
                    dst,
                    ptr,
                    bytes,
                    ty: NirTy::new(Ty::Named("Ptr".to_string(), vec![Ty::UInt8]), self.mode),
                });
                Some(dst)
            }
            "free_bytes_builtin" => {
                let ptr = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::RawFree { ptr }, dst, nir_block)
            }
            "byte_buffer_new_builtin"
            | "byte_buffer_clone_builtin"
            | "byte_buffer_len_builtin"
            | "byte_buffer_capacity_builtin"
            | "byte_buffer_append_builtin"
            | "byte_buffer_get_builtin"
            | "byte_buffer_set_builtin"
            | "byte_buffer_align_builtin"
            | "byte_buffer_slice_builtin"
            | "byte_buffer_view_len_builtin"
            | "byte_buffer_view_get_builtin"
            | "byte_buffer_view_release_builtin"
            | "byte_buffer_snapshot_builtin"
            | "byte_buffer_release_builtin" => {
                use crate::nir::instr::ByteBufferOp;
                let (op, arity, result_ty) = match name {
                    "byte_buffer_new_builtin" => (
                        ByteBufferOp::New,
                        1,
                        Ty::Named("ByteBuffer".to_string(), vec![]),
                    ),
                    "byte_buffer_clone_builtin" => (
                        ByteBufferOp::Clone,
                        1,
                        Ty::Named("ByteBuffer".to_string(), vec![]),
                    ),
                    "byte_buffer_len_builtin" => (ByteBufferOp::Length, 1, Ty::Int),
                    "byte_buffer_capacity_builtin" => (ByteBufferOp::Capacity, 1, Ty::Int),
                    "byte_buffer_append_builtin" => (ByteBufferOp::Append, 2, Ty::Int),
                    "byte_buffer_get_builtin" => (ByteBufferOp::Get, 2, Ty::Int),
                    "byte_buffer_set_builtin" => (ByteBufferOp::Set, 3, Ty::Int),
                    "byte_buffer_align_builtin" => (
                        ByteBufferOp::Align,
                        2,
                        Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                    ),
                    "byte_buffer_slice_builtin" => (
                        ByteBufferOp::Slice,
                        3,
                        Ty::Result(
                            Box::new(Ty::Named("ByteBufferView".to_string(), vec![])),
                            Box::new(Ty::String),
                        ),
                    ),
                    "byte_buffer_view_len_builtin" => (ByteBufferOp::ViewLength, 1, Ty::Int),
                    "byte_buffer_view_get_builtin" => (ByteBufferOp::ViewGet, 2, Ty::Int),
                    "byte_buffer_view_release_builtin" => (ByteBufferOp::ViewRelease, 1, Ty::Int),
                    "byte_buffer_snapshot_builtin" => {
                        (ByteBufferOp::Snapshot, 1, Ty::List(Box::new(Ty::Int)))
                    }
                    _ => (ByteBufferOp::Release, 1, Ty::Int),
                };
                let args = (0..arity)
                    .map(|index| self.host_arg(arg_vals, index, false, nir_block))
                    .collect();
                nir_block.add_instr(Instr::ByteBuffer {
                    dst,
                    op,
                    args,
                    ty: NirTy::new(result_ty, self.mode),
                });
                Some(dst)
            }
            "ordered_map_new_builtin"
            | "ordered_map_len_builtin"
            | "ordered_map_insert_builtin"
            | "ordered_map_contains_builtin"
            | "ordered_map_get_or_builtin"
            | "ordered_map_remove_builtin"
            | "ordered_map_key_at_builtin"
            | "ordered_map_value_at_builtin"
            | "ordered_map_release_builtin"
            | "ordered_set_new_builtin"
            | "ordered_set_len_builtin"
            | "ordered_set_insert_builtin"
            | "ordered_set_contains_builtin"
            | "ordered_set_remove_builtin"
            | "ordered_set_at_builtin"
            | "ordered_set_release_builtin" => {
                use crate::nir::instr::OrderedCollectionOp as Op;
                let op = match name {
                    "ordered_map_new_builtin" => Op::MapNew,
                    "ordered_map_len_builtin" => Op::MapLength,
                    "ordered_map_insert_builtin" => Op::MapInsert,
                    "ordered_map_contains_builtin" => Op::MapContains,
                    "ordered_map_get_or_builtin" => Op::MapGetOr,
                    "ordered_map_remove_builtin" => Op::MapRemove,
                    "ordered_map_key_at_builtin" => Op::MapKeyAt,
                    "ordered_map_value_at_builtin" => Op::MapValueAt,
                    "ordered_map_release_builtin" => Op::MapRelease,
                    "ordered_set_new_builtin" => Op::SetNew,
                    "ordered_set_len_builtin" => Op::SetLength,
                    "ordered_set_insert_builtin" => Op::SetInsert,
                    "ordered_set_contains_builtin" => Op::SetContains,
                    "ordered_set_remove_builtin" => Op::SetRemove,
                    "ordered_set_at_builtin" => Op::SetAt,
                    _ => Op::SetRelease,
                };
                let container_ty = if matches!(op, Op::MapNew | Op::SetNew) {
                    result_ty
                } else {
                    call_args.first().map(|arg| &arg.ty).unwrap_or(&Ty::Error)
                };
                let (key_ty, value_ty) = match container_ty {
                    Ty::Named(name, args) if name == "OrderedMap" && args.len() == 2 => {
                        (args[0].clone(), Some(args[1].clone()))
                    }
                    Ty::Named(name, args) if name == "OrderedSet" && args.len() == 1 => {
                        (args[0].clone(), None)
                    }
                    _ => (Ty::Error, None),
                };
                let key_kind = match key_ty {
                    Ty::Int | Ty::Int8 | Ty::Int16 | Ty::Int32 => 0,
                    Ty::UInt | Ty::UInt8 | Ty::UInt16 | Ty::UInt32 => 1,
                    Ty::Bool => 2,
                    Ty::Char => 3,
                    Ty::String => 4,
                    Ty::Unit => 5,
                    _ => 6,
                };
                let compare_func = if key_kind == 6 {
                    self.trait_impl_methods
                        .iter()
                        .find(|method| {
                            method.trait_name == "Ord"
                                && method.method_name == "compare"
                                && method.receiver_ty == key_ty
                        })
                        .and_then(|method| {
                            self.func_infos
                                .iter()
                                .find(|(function, _, _)| function == &method.function_name)
                                .map(|(_, func_id, _)| *func_id)
                        })
                } else {
                    None
                };
                nir_block.add_instr(Instr::OrderedCollection {
                    dst,
                    op,
                    args: arg_vals.to_vec(),
                    ty: NirTy::new(result_ty.clone(), self.mode),
                    key_ty,
                    value_ty,
                    key_kind,
                    compare_func,
                });
                Some(dst)
            }
            // Phase 6/Wave 0 (ADR-020/021): monotonic clock + explicit
            // RNG. Scalar `Int` shapes (no aggregates), so these join
            // the VM-executed set with interpreter-identical semantics
            // (see `vm.rs`); native fails loud until the backend track
            // lowers them (same VM-only precedent as the aggregate
            // builtins above, but genuinely lowerable — timers are
            // values, so no loud-fail is *added* here).
            "time_mono_ms_builtin" => {
                nir_block.add_instr(Instr::TimeMonoMs { dst });
                Some(dst)
            }
            // Wall-clock millis since the Unix epoch. Same scalar `Int`
            // shape and same VM-executed set as the monotonic clock
            // above; native backends reject it loudly via their
            // `is_supported` allowlists (matching `TimeMonoMs`).
            "time_unix_ms_builtin" => {
                nir_block.add_instr(Instr::TimeUnixMs { dst });
                Some(dst)
            }
            "rng_seed_builtin" => {
                let seed = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::RngSeed { dst, seed });
                Some(dst)
            }
            "rng_next_builtin" => {
                let handle = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::RngNext { dst, handle });
                Some(dst)
            }
            // Phase 6/M5 (ADR-024): cooperative task cancellation. One
            // statement-shaped instruction for the whole effect (the
            // flag write), same epilogue as `sleep_builtin`; the
            // cancelled value is the TARGET's, observed at its own
            // `await`, so nothing is returned here.
            "task_cancel_builtin" => {
                let handle = self.host_arg(arg_vals, 0, false, nir_block);
                emit_unit(self, Instr::TaskCancel { handle }, dst, nir_block)
            }
            _ => None,
        }
    }

    /// Lower one managed-mode (ARC) builtin call to its dedicated
    /// instruction. Returns `Some(dst)` when `name` is a managed builtin,
    /// `None` otherwise so the caller falls through to ordinary `Call` lowering.
    fn lower_managed_builtin(
        &mut self,
        name: &str,
        arg_vals: &[ValueId],
        result_ty: &Ty,
        dst: ValueId,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        // Every arm here emits the instruction that ACTUALLY performs the
        // operation. The previous version of this function fabricated
        // results instead: `weak_create_builtin` emitted an `ArcRetain`
        // (silently bumping the refcount it was supposed only to observe)
        // and then bound its result to a `Const Unit` *typed as* `Weak`,
        // and `unowned_create_builtin` fabricated a `Const Unit` typed
        // as `Unowned` with no back-reference behind it at all. Both
        // produced well-typed values that meant nothing, which is the
        // silent-no-op failure the runtime invariants ban. `arc_retain`
        // also disagreed with the interpreter, which returns the `Arc`
        // while this bound `Unit`.
        //
        // Most managed wrapper types are erased in NIR; `arc_load` keeps
        // the expression's resolved payload type so native backends can
        // decode the stored machine word correctly.
        let mode = self.mode;
        let arc_ty = || NirTy::new(Ty::Named("Arc".to_string(), vec![Ty::Unknown]), mode);
        // Bind `dst` to Unit for the statement-shaped refcount ops.
        fn unit(
            slf: &mut LoweringContext,
            dst: ValueId,
            mode: crate::nir::types::Mode,
            nb: &mut crate::nir::module::Block,
        ) -> Option<ValueId> {
            nb.add_instr(Instr::Const {
                dst,
                value: ConstValue::Unit,
                ty: NirTy::new(Ty::Unit, mode),
            });
            Some(dst)
        }
        match name {
            // `T -> Arc<T>`: move the value onto the managed heap.
            "heap_alloc_builtin" => {
                let val = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = arc_ty();
                nir_block.add_instr(Instr::HeapAlloc { dst, src: val, ty });
                Some(dst)
            }
            // `Arc<T> -> Arc<T>`: one more strong reference to the SAME
            // object, returned so the count bump is usable as a value.
            "arc_retain_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::ArcRetain { src });
                nir_block.add_instr(Instr::Move { dst, src });
                Some(dst)
            }
            // `Arc<T> -> ()`: drop one strong reference.
            "arc_release_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::ArcRelease { src });
                unit(self, dst, mode, nir_block)
            }
            // `Arc<T> -> T`: read through the strong reference.
            "arc_load_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = NirTy::new(result_ty.clone(), mode);
                nir_block.add_instr(Instr::ArcLoad { dst, src, ty });
                Some(dst)
            }
            // `Arc<T> -> Int`: heap identity.
            "arc_id_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                nir_block.add_instr(Instr::ArcId { dst, src });
                Some(dst)
            }
            // `Arc<T> -> Weak<T>`: observe without owning. Deliberately
            // does NOT retain, which is the whole difference from
            // `arc_retain_builtin`.
            "weak_create_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = NirTy::new(result_ty.clone(), mode);
                nir_block.add_instr(Instr::WeakCreate { dst, src, ty });
                self.track_resource(dst, result_ty);
                Some(dst)
            }
            // `Weak<T> -> Option<Arc<T>>`: upgrade, or `None` if freed.
            "weak_load_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = NirTy::new(result_ty.clone(), mode);
                nir_block.add_instr(Instr::WeakLoad { dst, src, ty });
                Some(dst)
            }
            // `Arc<T> -> Unowned<T>`: a real back-reference, not refcounted.
            "unowned_create_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = NirTy::new(result_ty.clone(), mode);
                nir_block.add_instr(Instr::UnownedCreate { dst, src, ty });
                self.track_resource(dst, result_ty);
                Some(dst)
            }
            // `Unowned<T> -> T`: the pointee, trapping when it is gone.
            "unowned_load_builtin" => {
                let src = self.host_arg(arg_vals, 0, false, nir_block);
                let ty = NirTy::new(result_ty.clone(), mode);
                nir_block.add_instr(Instr::UnownedLoad { dst, src, ty });
                Some(dst)
            }
            _ => None,
        }
    }

    fn lower_range_for(
        &mut self,
        binding: &str,
        start: &TypedExpr,
        end: &TypedExpr,
        inclusive: bool,
        body: &[TypedStmt],
        nir_block: &mut crate::nir::module::Block,
    ) {
        let start_value = self.lower_expr(start, nir_block);
        let end_value = self.lower_expr(end, nir_block);
        let preheader = nir_block.id;
        let header_id = self.module.new_block_id();
        let body_id = self.module.new_block_id();
        let continue_id = self.module.new_block_id();
        let increment_id = self.module.new_block_id();
        let exit_id = self.module.new_block_id();
        let carried_index = self.fresh_value();

        nir_block.set_terminator(Instr::Branch { target: header_id });

        let mut header = crate::nir::module::Block::new(header_id);
        let index = self.fresh_value();
        header.add_instr(Instr::Phi {
            dst: index,
            incoming: vec![(start_value, preheader), (carried_index, increment_id)],
            ty: NirTy::new(Ty::Int, self.mode),
        });
        let condition = self.fresh_value();
        header.add_instr(Instr::ICmp {
            dst: condition,
            op: if inclusive { CmpOp::Le } else { CmpOp::Lt },
            lhs: index,
            rhs: end_value,
        });
        header.set_terminator(Instr::CondBranch {
            cond: condition,
            then_block: body_id,
            else_block: exit_id,
        });

        let mut body_block = crate::nir::module::Block::new(body_id);
        self.local_values.insert(binding.to_string(), index);
        let previous_exit = self.loop_exit.replace(exit_id);
        let previous_continue = self.loop_cont.replace(continue_id);
        let _ = self.lower_stmts_with_result(body, &Ty::Unit, &mut body_block);
        self.loop_exit = previous_exit;
        self.loop_cont = previous_continue;
        if !body_block.has_terminator() {
            body_block.set_terminator(Instr::Branch {
                target: continue_id,
            });
        }

        let mut continue_block = crate::nir::module::Block::new(continue_id);
        if inclusive {
            let more = self.fresh_value();
            continue_block.add_instr(Instr::ICmp {
                dst: more,
                op: CmpOp::Lt,
                lhs: index,
                rhs: end_value,
            });
            continue_block.set_terminator(Instr::CondBranch {
                cond: more,
                then_block: increment_id,
                else_block: exit_id,
            });
        } else {
            continue_block.set_terminator(Instr::Branch {
                target: increment_id,
            });
        }

        let mut increment_block = crate::nir::module::Block::new(increment_id);
        let one = self.fresh_value();
        increment_block.add_instr(Instr::Const {
            dst: one,
            value: ConstValue::Int(1),
            ty: NirTy::new(Ty::Int, self.mode),
        });
        increment_block.add_instr(Instr::Add {
            dst: carried_index,
            lhs: index,
            rhs: one,
            ty: NirTy::new(Ty::Int, self.mode),
        });
        increment_block.set_terminator(Instr::Branch { target: header_id });
        self.local_values.insert(binding.to_string(), carried_index);

        let merge_id = self.module.new_block_id();
        let mut exit_block = crate::nir::module::Block::new(exit_id);
        exit_block.set_terminator(Instr::Branch { target: merge_id });

        if let Some(function) = self
            .module
            .functions
            .iter_mut()
            .find(|function| function.name == self.current_func.clone().unwrap_or_default())
        {
            function.add_block(header);
            function.add_block(body_block);
            function.add_block(continue_block);
            function.add_block(increment_block);
            function.add_block(exit_block);
        }
        self.split_current_block(nir_block, crate::nir::module::Block::new(merge_id));
    }

    fn lower_member_set(
        &mut self,
        target: &crate::hir::items::TypedExpr,
        value: ValueId,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        let crate::hir::items::TypedExprKind::Member { object, .. } = &target.kind else {
            return None;
        };
        let object_value = self.lower_expr(object, nir_block);
        self.lower_member_set_with_object(target, object_value, value, nir_block)
    }

    fn lower_member_set_with_object(
        &mut self,
        target: &crate::hir::items::TypedExpr,
        object_value: ValueId,
        value: ValueId,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        let crate::hir::items::TypedExprKind::Member { object, field } = &target.kind else {
            return None;
        };
        let updated = self.fresh_value();
        nir_block.add_instr(Instr::FieldSet {
            dst: updated,
            obj: object_value,
            field: field.clone(),
            val: value,
        });
        match &object.kind {
            crate::hir::items::TypedExprKind::Ident(name) => {
                self.local_values.insert(name.clone(), updated);
            }
            crate::hir::items::TypedExprKind::Member { .. } => {
                self.lower_member_set(object, updated, nir_block)?;
            }
            _ => {}
        }
        Some(updated)
    }

    fn lower_compound_value(
        &mut self,
        op: &crate::ast::AssignOp,
        lhs: ValueId,
        rhs: ValueId,
        ty: &Ty,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        let dst = self.fresh_value();
        let ty = NirTy::new(ty.clone(), self.mode);
        match op {
            crate::ast::AssignOp::PlusEq => {
                nir_block.add_instr(Instr::Add { dst, lhs, rhs, ty });
            }
            crate::ast::AssignOp::MinusEq => {
                nir_block.add_instr(Instr::Sub { dst, lhs, rhs, ty });
            }
            crate::ast::AssignOp::StarEq => {
                nir_block.add_instr(Instr::Mul { dst, lhs, rhs, ty });
            }
            crate::ast::AssignOp::SlashEq => {
                nir_block.add_instr(Instr::Div { dst, lhs, rhs, ty });
            }
            crate::ast::AssignOp::PercentEq => {
                nir_block.add_instr(Instr::Rem { dst, lhs, rhs, ty });
            }
            crate::ast::AssignOp::AmpEq => {
                nir_block.add_instr(Instr::Bitwise {
                    dst,
                    op: BitwiseOp::And,
                    lhs,
                    rhs,
                    ty,
                });
            }
            crate::ast::AssignOp::PipeEq => {
                nir_block.add_instr(Instr::Bitwise {
                    dst,
                    op: BitwiseOp::Or,
                    lhs,
                    rhs,
                    ty,
                });
            }
            crate::ast::AssignOp::CaretEq => {
                nir_block.add_instr(Instr::Bitwise {
                    dst,
                    op: BitwiseOp::Xor,
                    lhs,
                    rhs,
                    ty,
                });
            }
            crate::ast::AssignOp::ShlEq => {
                nir_block.add_instr(Instr::Bitwise {
                    dst,
                    op: BitwiseOp::Shl,
                    lhs,
                    rhs,
                    ty,
                });
            }
            crate::ast::AssignOp::ShrEq => {
                nir_block.add_instr(Instr::Bitwise {
                    dst,
                    op: BitwiseOp::Shr,
                    lhs,
                    rhs,
                    ty,
                });
            }
            crate::ast::AssignOp::Eq => unreachable!("plain assignment has no compound value"),
        }
        dst
    }

    fn lower_stmt(
        &mut self,
        stmt: &crate::hir::items::TypedStmt,
        nir_block: &mut crate::nir::module::Block,
    ) {
        use crate::hir::items::TypedStmtKind;
        match &stmt.kind {
            TypedStmtKind::Let { name, value, .. } => {
                let val = self.lower_expr(value, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                self.local_values.insert(name.clone(), dst);
                nir_block.add_instr(Instr::Move { dst, src: val });
            }
            TypedStmtKind::Var { name, value, .. } => {
                let val = self.lower_expr(value, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                self.local_values.insert(name.clone(), dst);
                nir_block.add_instr(Instr::Move { dst, src: val });
            }
            TypedStmtKind::Decl { name, value, .. } => {
                let val = self.lower_expr(value, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                self.local_values.insert(name.clone(), dst);
                nir_block.add_instr(Instr::Move { dst, src: val });
            }
            TypedStmtKind::Expr(expr) => {
                self.lower_expr(expr, nir_block);
            }
            TypedStmtKind::Defer(expression) => {
                if let Some(scope) = self.defer_scopes.last_mut() {
                    scope.push(expression.clone());
                }
            }
            TypedStmtKind::Return(value) => {
                let val = value
                    .as_ref()
                    .map(|value| self.lower_expr(value, nir_block));
                self.emit_defers_from(0, nir_block);
                if let (Some(val), Some(value)) = (val, value.as_ref()) {
                    self.emit_resource_retain(val, scope_resource(&value.ty), nir_block);
                }
                self.emit_resource_cleanups_from(0, nir_block);
                if let Some(val) = val {
                    nir_block.set_terminator(Instr::Return { val: Some(val) });
                } else {
                    nir_block.set_terminator(Instr::Return { val: None });
                }
            }
            TypedStmtKind::Assign { target, op, value } => {
                let value_val = self.lower_expr(value, nir_block);
                if *op != crate::ast::AssignOp::Eq {
                    if let crate::hir::items::TypedExprKind::Ident(name) = &target.kind {
                        if let Some(id) = self.static_ids.get(name).copied() {
                            let current = self.fresh_value();
                            nir_block.add_instr(Instr::StaticLoad {
                                dst: current,
                                id,
                                ty: NirTy::new(target.ty.clone(), self.mode),
                            });
                            let updated = self.lower_compound_value(
                                op, current, value_val, &target.ty, nir_block,
                            );
                            nir_block.add_instr(Instr::StaticStore {
                                id,
                                src: updated,
                                ty: NirTy::new(target.ty.clone(), self.mode),
                            });
                            return;
                        }
                        if let Some(ptr) = self.addressed_locals.get(name).copied() {
                            let current = self.fresh_value();
                            nir_block.add_instr(Instr::Load {
                                dst: current,
                                src: ptr,
                                ty: NirTy::new(target.ty.clone(), self.mode),
                            });
                            let updated = self.lower_compound_value(
                                op, current, value_val, &target.ty, nir_block,
                            );
                            nir_block.add_instr(Instr::Store { val: updated, ptr });
                            return;
                        }
                    }
                    if let crate::hir::items::TypedExprKind::UnaryOp {
                        op: crate::ast::UnaryOp::Deref,
                        operand,
                    } = &target.kind
                    {
                        let ptr = self.lower_expr(operand, nir_block);
                        let current = self.fresh_value();
                        nir_block.add_instr(Instr::Load {
                            dst: current,
                            src: ptr,
                            ty: NirTy::new(target.ty.clone(), self.mode),
                        });
                        let updated = self
                            .lower_compound_value(op, current, value_val, &target.ty, nir_block);
                        nir_block.add_instr(Instr::Store { val: updated, ptr });
                        return;
                    }
                    if let crate::hir::items::TypedExprKind::Member { object, field } = &target.kind
                    {
                        let object_value = self.lower_expr(object, nir_block);
                        let current = self.fresh_value();
                        nir_block.add_instr(Instr::FieldGet {
                            dst: current,
                            obj: object_value,
                            field: field.clone(),
                            ty: NirTy::new(target.ty.clone(), self.mode),
                        });
                        let updated = self
                            .lower_compound_value(op, current, value_val, &target.ty, nir_block);
                        self.lower_member_set_with_object(target, object_value, updated, nir_block);
                        return;
                    }
                    let current = self.lower_expr(target, nir_block);
                    let updated =
                        self.lower_compound_value(op, current, value_val, &target.ty, nir_block);
                    nir_block.add_instr(Instr::Move {
                        dst: current,
                        src: updated,
                    });
                    return;
                }
                if let crate::hir::items::TypedExprKind::Ident(name) = &target.kind {
                    if let Some(ptr) = self.addressed_locals.get(name).copied() {
                        nir_block.add_instr(Instr::Store {
                            val: value_val,
                            ptr,
                        });
                        return;
                    }
                    if let Some(id) = self.static_ids.get(name).copied() {
                        nir_block.add_instr(Instr::StaticStore {
                            id,
                            src: value_val,
                            ty: NirTy::new(target.ty.clone(), self.mode),
                        });
                        return;
                    }
                }
                if let crate::hir::items::TypedExprKind::UnaryOp {
                    op: crate::ast::UnaryOp::Deref,
                    operand,
                } = &target.kind
                {
                    let ptr = self.lower_expr(operand, nir_block);
                    nir_block.add_instr(Instr::Store {
                        val: value_val,
                        ptr,
                    });
                } else if matches!(target.kind, crate::hir::items::TypedExprKind::Member { .. }) {
                    if self
                        .lower_member_set(target, value_val, nir_block)
                        .is_none()
                    {
                        let target_val = self.lower_expr(target, nir_block);
                        nir_block.add_instr(Instr::Move {
                            dst: target_val,
                            src: value_val,
                        });
                    }
                } else {
                    let target_val = self.lower_expr(target, nir_block);
                    nir_block.add_instr(Instr::Move {
                        dst: target_val,
                        src: value_val,
                    });
                }
            }
            TypedStmtKind::If {
                condition,
                then_body,
                else_body,
            } => {
                // Statement position discards the value, but the merge swap
                // (control flow) still happens inside.
                let _ = self.lower_if_stmt(condition, then_body, else_body, &stmt.ty, nir_block);
            }
            TypedStmtKind::While { condition, body } => {
                let header_block = self.module.new_block_id();
                let body_block = self.module.new_block_id();
                let exit_block = self.module.new_block_id();
                let merge_block = self.module.new_block_id();

                nir_block.set_terminator(Instr::Branch {
                    target: header_block,
                });

                let mut header_nir_block = crate::nir::module::Block::new(header_block);
                let cond_val = self.lower_expr(condition, &mut header_nir_block);
                header_nir_block.set_terminator(Instr::CondBranch {
                    cond: cond_val,
                    then_block: body_block,
                    else_block: exit_block,
                });

                let mut body_nir_block = crate::nir::module::Block::new(body_block);
                let prev_exit = self.loop_exit.replace(exit_block);
                let prev_cont = self.loop_cont.replace(header_block);
                self.loop_defer_depths.push(self.defer_scopes.len());
                self.lower_stmts(body, &mut body_nir_block);
                self.loop_defer_depths.pop();
                self.loop_exit = prev_exit;
                self.loop_cont = prev_cont;
                if !body_nir_block.has_terminator() {
                    body_nir_block.set_terminator(Instr::Branch {
                        target: header_block,
                    });
                }

                // The old code left `exit` unterminated (VM NoTerminator on
                // loop exit) and kept emitting post-loop code into the
                // pre-loop block (running it before the loop). Converge via
                // a merge block swapped into `*nir_block` instead.
                let mut exit_nir_block = crate::nir::module::Block::new(exit_block);
                exit_nir_block.set_terminator(Instr::Branch {
                    target: merge_block,
                });

                if let Some(nir_func) = self
                    .module
                    .functions
                    .iter_mut()
                    .find(|f| f.name == self.current_func.clone().unwrap_or_default())
                {
                    nir_func.add_block(header_nir_block);
                    nir_func.add_block(body_nir_block);
                    nir_func.add_block(exit_nir_block);
                }

                let merge = crate::nir::module::Block::new(merge_block);
                self.split_current_block(nir_block, merge);
            }
            TypedStmtKind::Loop { body } => {
                let header_block = self.module.new_block_id();
                let body_block = self.module.new_block_id();
                let exit_block = self.module.new_block_id();

                nir_block.set_terminator(Instr::Branch {
                    target: header_block,
                });

                let mut header_nir_block = crate::nir::module::Block::new(header_block);
                let true_val = ValueId(self.next_local_index);
                self.next_local_index += 1;
                header_nir_block.add_instr(Instr::Const {
                    dst: true_val,
                    value: ConstValue::Bool(true),
                    ty: NirTy::new(Ty::Bool, self.mode),
                });
                header_nir_block.set_terminator(Instr::CondBranch {
                    cond: true_val,
                    then_block: body_block,
                    else_block: exit_block,
                });

                let mut body_nir_block = crate::nir::module::Block::new(body_block);
                let prev_exit = self.loop_exit.replace(exit_block);
                let prev_cont = self.loop_cont.replace(header_block);
                self.loop_defer_depths.push(self.defer_scopes.len());
                self.lower_stmts(body, &mut body_nir_block);
                self.loop_defer_depths.pop();
                self.loop_exit = prev_exit;
                self.loop_cont = prev_cont;
                if !body_nir_block.has_terminator() {
                    body_nir_block.set_terminator(Instr::Branch {
                        target: header_block,
                    });
                }

                // Reachable only via `break`; still terminated so the block
                // is never a NoTerminator hazard, then converged like While.
                let merge_block = self.module.new_block_id();
                let mut exit_nir_block = crate::nir::module::Block::new(exit_block);
                exit_nir_block.set_terminator(Instr::Branch {
                    target: merge_block,
                });

                if let Some(nir_func) = self
                    .module
                    .functions
                    .iter_mut()
                    .find(|f| f.name == self.current_func.clone().unwrap_or_default())
                {
                    nir_func.add_block(header_nir_block);
                    nir_func.add_block(body_nir_block);
                    nir_func.add_block(exit_nir_block);
                }

                let merge = crate::nir::module::Block::new(merge_block);
                self.split_current_block(nir_block, merge);
            }
            TypedStmtKind::For {
                binding,
                iterable,
                body,
            } => {
                if let crate::hir::items::TypedExprKind::Range {
                    start,
                    end,
                    inclusive,
                } = &iterable.kind
                {
                    self.lower_range_for(binding, start, end, *inclusive, body, nir_block);
                } else {
                    let iter_val = self.lower_expr(iterable, nir_block);

                    let len_val = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    nir_block.add_instr(Instr::ListLen {
                        dst: len_val,
                        src: iter_val,
                    });

                    let idx_val = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    nir_block.add_instr(Instr::Const {
                        dst: idx_val,
                        value: ConstValue::Int(0),
                        ty: NirTy::new(Ty::Int, self.mode),
                    });
                    self.local_values.insert(binding.clone(), idx_val);

                    let header_block = self.module.new_block_id();
                    let body_block = self.module.new_block_id();
                    let cont_block = self.module.new_block_id();
                    let exit_block = self.module.new_block_id();
                    // Pre-allocate the carried index id: the header Phi needs
                    // it before the cont block (which computes it) is built.
                    let carried_idx = self.fresh_value();
                    let pre_id = nir_block.id;

                    nir_block.set_terminator(Instr::Branch {
                        target: header_block,
                    });

                    // Header threads the loop index through a Phi: initial
                    // value on entry from the preheader, incremented value on
                    // back-edges. (Previously the header re-read the initial
                    // index every iteration — an infinite loop on any
                    // non-empty collection, masked until lists actually had
                    // length because StructNew used to build Structs.)
                    let mut header_nir_block = crate::nir::module::Block::new(header_block);
                    let idx_phi = self.fresh_value();
                    header_nir_block.add_instr(Instr::Phi {
                        dst: idx_phi,
                        incoming: vec![(idx_val, pre_id), (carried_idx, cont_block)],
                        ty: NirTy::new(Ty::Int, self.mode),
                    });
                    let cond_val = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    header_nir_block.add_instr(Instr::ICmp {
                        dst: cond_val,
                        op: CmpOp::Lt,
                        lhs: idx_phi,
                        rhs: len_val,
                    });
                    header_nir_block.set_terminator(Instr::CondBranch {
                        cond: cond_val,
                        then_block: body_block,
                        else_block: exit_block,
                    });

                    let mut body_nir_block = crate::nir::module::Block::new(body_block);
                    let elem_val = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    body_nir_block.add_instr(Instr::ListIndex {
                        dst: elem_val,
                        src: iter_val,
                        index: idx_phi,
                        ty: NirTy::new(
                            match &iterable.ty {
                                Ty::List(element) => element.as_ref().clone(),
                                Ty::Tuple(elements) => {
                                    elements.first().cloned().unwrap_or(Ty::Unknown)
                                }
                                _ => Ty::Unknown,
                            },
                            self.mode,
                        ),
                    });
                    self.local_values.insert(binding.clone(), elem_val);

                    let prev_exit = self.loop_exit.replace(exit_block);
                    let prev_cont = self.loop_cont.replace(cont_block);
                    self.loop_defer_depths.push(self.defer_scopes.len());
                    let _body_result =
                        self.lower_stmts_with_result(body, &Ty::Unit, &mut body_nir_block);
                    self.loop_defer_depths.pop();
                    self.loop_exit = prev_exit;
                    self.loop_cont = prev_cont;

                    // Never overwrite an existing terminator: the body may end
                    // in `return`/`break`/`continue`, whose targets were chosen
                    // deliberately. (Checking only for Return here used to
                    // clobber `break`/`continue` branches back into the loop.)
                    if !body_nir_block.has_terminator() {
                        body_nir_block.set_terminator(Instr::Branch { target: cont_block });
                    }

                    let mut cont_nir_block = crate::nir::module::Block::new(cont_block);
                    let next_idx = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    cont_nir_block.add_instr(Instr::Const {
                        dst: next_idx,
                        value: ConstValue::Int(1),
                        ty: NirTy::new(Ty::Int, self.mode),
                    });
                    cont_nir_block.add_instr(Instr::Add {
                        dst: carried_idx,
                        lhs: idx_phi,
                        rhs: next_idx,
                        ty: NirTy::new(Ty::Int, self.mode),
                    });
                    self.local_values.insert(binding.clone(), carried_idx);
                    cont_nir_block.set_terminator(Instr::Branch {
                        target: header_block,
                    });

                    // Loop exit converges to a merge (swapped into current) so
                    // post-loop code — including a trailing value the function
                    // returns — actually runs. The old `Return None` here
                    // discarded loop-carried results (e.g. an accumulator) and
                    // skipped everything after the loop.
                    let merge_block = self.module.new_block_id();
                    let mut exit_nir_block = crate::nir::module::Block::new(exit_block);
                    exit_nir_block.set_terminator(Instr::Branch {
                        target: merge_block,
                    });

                    if let Some(nir_func) = self
                        .module
                        .functions
                        .iter_mut()
                        .find(|f| f.name == self.current_func.clone().unwrap_or_default())
                    {
                        nir_func.add_block(header_nir_block);
                        nir_func.add_block(body_nir_block);
                        nir_func.add_block(cont_nir_block);
                        nir_func.add_block(exit_nir_block);
                    }

                    let merge = crate::nir::module::Block::new(merge_block);
                    self.split_current_block(nir_block, merge);
                }
            }
            TypedStmtKind::Match { scrutinee, arms } => {
                // Statement position discards the value (control flow + swap
                // still happen inside).
                let scrut_val = self.lower_expr(scrutinee, nir_block);
                let _ = self.lower_match(scrut_val, &scrutinee.ty, arms, &stmt.ty, nir_block);
            }
            TypedStmtKind::Unsafe(body) => {
                self.lower_stmts(body, nir_block);
            }
            TypedStmtKind::TaskGroup(_) => {
                unreachable!(
                    "`task_group` reached NIR lowering before structured concurrency support"
                )
            }
            // `break [value]` — evaluate the value for side effects, discard
            // it (loops have no value channel), and jump to the loop exit.
            // Outside a loop this is unreachable: typeck rejects it (E0205),
            // so a missing cursor here means an invalid program slipped
            // through — trap loudly rather than falling through.
            TypedStmtKind::Break(value) => {
                if let Some(v) = value {
                    self.lower_expr(v, nir_block);
                }
                if let Some(scope_depth) = self.loop_defer_depths.last().copied() {
                    self.emit_defers_from(scope_depth, nir_block);
                    self.emit_resource_cleanups_from(scope_depth, nir_block);
                }
                match self.loop_exit {
                    Some(target) => nir_block.set_terminator(Instr::Branch { target }),
                    None => nir_block.set_terminator(Instr::Unreachable),
                }
            }
            // `continue` — jump to the loop's continue point (re-check
            // header for `while`/`loop`, increment block for `for`).
            TypedStmtKind::Continue => {
                if let Some(scope_depth) = self.loop_defer_depths.last().copied() {
                    self.emit_defers_from(scope_depth, nir_block);
                    self.emit_resource_cleanups_from(scope_depth, nir_block);
                }
                match self.loop_cont {
                    Some(target) => nir_block.set_terminator(Instr::Branch { target }),
                    None => nir_block.set_terminator(Instr::Unreachable),
                }
            }
        }
    }

    /// Lower an `if` (condition + arms) with merge convergence, returning
    /// the merged arm value when one flows (tail position). The merge block
    /// is swapped into `*nir_block` so later code emits after the branch.
    /// Terminated arms are excluded from the Phi; a missing `else` yields
    /// Unit. A merge with no incoming arms is marked unreachable.
    fn lower_if_stmt(
        &mut self,
        condition: &TypedExpr,
        then_body: &[TypedStmt],
        else_body: &Option<Vec<TypedStmt>>,
        result_ty: &Ty,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        let cond_val = self.lower_expr(condition, nir_block);
        let then_id = self.module.new_block_id();
        let else_id = self.module.new_block_id();
        let merge_id = self.module.new_block_id();

        let mut then_temp = crate::nir::module::Block::new(then_id);
        let then_val = self
            .lower_stmts_with_result(then_body, result_ty, &mut then_temp)
            .unwrap_or_else(|| self.unit_value(&mut then_temp));
        // Any terminator means the arm cannot reach the merge (return,
        // break/continue, or unreachable).
        let then_reaches_merge = !then_temp.has_terminator();
        let then_val = if then_reaches_merge && matches!(result_ty, Ty::Unit) {
            self.unit_value(&mut then_temp)
        } else {
            then_val
        };
        if then_reaches_merge {
            then_temp.set_terminator(Instr::Branch { target: merge_id });
        }
        let then_exit = then_temp.id;
        self.add_block_to_current_func(then_temp);

        let mut else_temp = crate::nir::module::Block::new(else_id);
        let else_val = match else_body {
            Some(stmts) => self
                .lower_stmts_with_result(stmts, result_ty, &mut else_temp)
                .unwrap_or_else(|| self.unit_value(&mut else_temp)),
            None => self.unit_value(&mut else_temp),
        };
        let else_reaches_merge = !else_temp.has_terminator();
        let else_val = if else_reaches_merge && matches!(result_ty, Ty::Unit) {
            self.unit_value(&mut else_temp)
        } else {
            else_val
        };
        if else_reaches_merge {
            else_temp.set_terminator(Instr::Branch { target: merge_id });
        }
        let else_exit = else_temp.id;
        self.add_block_to_current_func(else_temp);

        nir_block.set_terminator(Instr::CondBranch {
            cond: cond_val,
            then_block: then_id,
            else_block: else_id,
        });

        let mut incoming = Vec::new();
        if then_reaches_merge {
            incoming.push((then_val, then_exit));
        }
        if else_reaches_merge {
            incoming.push((else_val, else_exit));
        }
        if incoming.is_empty() {
            // Both arms terminate. Mark the merge unreachable so an outer
            // branch doesn't mistake this nested if for a fallthrough path.
            let mut merge = crate::nir::module::Block::new(merge_id);
            merge.set_terminator(Instr::Unreachable);
            self.split_current_block(nir_block, merge);
            None
        } else {
            let dst = self.fresh_value();
            let mut merge = crate::nir::module::Block::new(merge_id);
            merge.add_instr(Instr::Phi {
                dst,
                incoming,
                ty: NirTy::new(result_ty.clone(), self.mode),
            });
            self.track_resource(dst, result_ty);
            self.split_current_block(nir_block, merge);
            Some(dst)
        }
    }

    /// Lower a `match` (statement or expression form — identical shape) to
    /// a test chain, returning the merged arm value when one flows.
    ///
    /// Shape: the current block branches to the first test; each test
    /// branches to its arm body or the next test; the last test falls
    /// through to a `trap` block (`Unreachable`, mirroring the
    /// interpreter's "no arm matched" panic); taken arms converge on a
    /// merge block (Phi) swapped into `*nir_block`.
    ///
    /// This mirrors `interp::eval_match` exactly: arm order, guard
    /// semantics (bindings visible, `false` tries the next arm), payload
    /// binding, and the quirky-but-specified prelude rules (`Some` needs
    /// exactly one subpattern; `None` ignores subpatterns). The previous
    /// lowering dispatched on *positional arm index* via `Switch`, so any
    /// non-enum scrutinee (ints, Options) always took arm 0, and arm-tail
    /// expressions were evaluated *twice* (once by the body pass, once
    /// for the Phi value).
    fn lower_match(
        &mut self,
        scrut_val: ValueId,
        scrut_ty: &Ty,
        arms: &[TypedArm],
        result_ty: &Ty,
        nir_block: &mut crate::nir::module::Block,
    ) -> Option<ValueId> {
        if arms.is_empty() {
            nir_block.set_terminator(Instr::Unreachable);
            return None;
        }

        let merge_id = self.module.new_block_id();
        let trap_id = self.module.new_block_id();
        let test_ids: Vec<BlockId> = arms.iter().map(|_| self.module.new_block_id()).collect();
        nir_block.set_terminator(Instr::Branch {
            target: test_ids[0],
        });

        let mut incoming = Vec::new();
        for (i, arm) in arms.iter().enumerate() {
            let next_id = if i + 1 < arms.len() {
                test_ids[i + 1]
            } else {
                trap_id
            };
            let body_id = self.module.new_block_id();

            let mut test = crate::nir::module::Block::new(test_ids[i]);
            self.lower_pattern_test(
                &arm.pattern,
                scrut_val,
                scrut_ty,
                body_id,
                next_id,
                &mut test,
            );
            self.add_block_to_current_func(test);

            // Arm body: bindings first (guards see them, as in the
            // interpreter), then an optional guard split, then statements.
            let mut body = crate::nir::module::Block::new(body_id);
            self.bind_pattern(&arm.pattern, scrut_val, scrut_ty, &mut body);
            let mut exec = if let Some(guard) = &arm.guard {
                let rest_id = self.module.new_block_id();
                let guard_val = self.lower_expr(guard, &mut body);
                body.set_terminator(Instr::CondBranch {
                    cond: guard_val,
                    then_block: rest_id,
                    else_block: next_id,
                });
                self.add_block_to_current_func(body);
                crate::nir::module::Block::new(rest_id)
            } else {
                body
            };
            let val = self
                .lower_stmts_with_result(&arm.body, result_ty, &mut exec)
                .unwrap_or_else(|| self.unit_value(&mut exec));
            if !exec.has_terminator() {
                let val = if matches!(result_ty, Ty::Unit) {
                    self.unit_value(&mut exec)
                } else {
                    val
                };
                exec.set_terminator(Instr::Branch { target: merge_id });
                incoming.push((val, exec.id));
            }
            self.add_block_to_current_func(exec);
        }

        let mut trap = crate::nir::module::Block::new(trap_id);
        trap.set_terminator(Instr::Unreachable);
        self.add_block_to_current_func(trap);

        if incoming.is_empty() {
            let mut merge = crate::nir::module::Block::new(merge_id);
            merge.set_terminator(Instr::Unreachable);
            self.split_current_block(nir_block, merge);
            None
        } else {
            let dst = self.fresh_value();
            let mut merge = crate::nir::module::Block::new(merge_id);
            merge.add_instr(Instr::Phi {
                dst,
                incoming,
                ty: NirTy::new(result_ty.clone(), self.mode),
            });
            self.track_resource(dst, result_ty);
            self.split_current_block(nir_block, merge);
            Some(dst)
        }
    }

    /// Emit one arm's discriminant test into `test`: branch to `arm_id` on
    /// match, `next_id` otherwise. Mirrors `interp::pattern_matches`.
    fn lower_pattern_test(
        &mut self,
        pattern: &TypedPattern,
        scrut_val: ValueId,
        scrut_ty: &Ty,
        arm_id: BlockId,
        next_id: BlockId,
        test: &mut crate::nir::module::Block,
    ) {
        match pattern {
            // Wildcards and bare identifiers match unconditionally (a lone
            // name is a binding in both the typecker and the interpreter).
            TypedPattern::Wildcard | TypedPattern::Ident(_) => {
                test.set_terminator(Instr::Branch { target: arm_id });
            }
            TypedPattern::Literal(lit) => {
                let expected = self.fresh_value();
                test.add_instr(Instr::Const {
                    dst: expected,
                    value: Self::lit_to_const(lit),
                    ty: NirTy::new(scrut_ty.clone(), self.mode),
                });
                let t = self.fresh_value();
                test.add_instr(Instr::ICmp {
                    dst: t,
                    op: CmpOp::Eq,
                    lhs: scrut_val,
                    rhs: expected,
                });
                test.set_terminator(Instr::CondBranch {
                    cond: t,
                    then_block: arm_id,
                    else_block: next_id,
                });
            }
            TypedPattern::Variant(name, subs) => {
                match name.as_str() {
                    // Prelude result constructors use the same explicit
                    // tag convention as user enums: Some/Err = 1, None/Ok = 0.
                    "Some" | "Ok" if subs.len() == 1 => {
                        let tag = self.fresh_value();
                        test.add_instr(Instr::EnumTag {
                            dst: tag,
                            src: scrut_val,
                        });
                        let expected = self.fresh_value();
                        let expected_tag = i64::from(name == "Some");
                        test.add_instr(Instr::Const {
                            dst: expected,
                            value: ConstValue::Int(expected_tag as i128),
                            ty: NirTy::new(Ty::Int, self.mode),
                        });
                        let matches = self.fresh_value();
                        test.add_instr(Instr::ICmp {
                            dst: matches,
                            op: CmpOp::Eq,
                            lhs: tag,
                            rhs: expected,
                        });
                        test.set_terminator(Instr::CondBranch {
                            cond: matches,
                            then_block: arm_id,
                            else_block: next_id,
                        });
                    }
                    // Empty constructors compare tags; None ignores any
                    // subpatterns, matching the interpreter.
                    "None" | "Err" if subs.len() <= 1 => {
                        let tag = self.fresh_value();
                        test.add_instr(Instr::EnumTag {
                            dst: tag,
                            src: scrut_val,
                        });
                        let expected = self.fresh_value();
                        let expected_tag = i64::from(name == "Err");
                        test.add_instr(Instr::Const {
                            dst: expected,
                            value: ConstValue::Int(expected_tag as i128),
                            ty: NirTy::new(Ty::Int, self.mode),
                        });
                        let matches = self.fresh_value();
                        test.add_instr(Instr::ICmp {
                            dst: matches,
                            op: CmpOp::Eq,
                            lhs: tag,
                            rhs: expected,
                        });
                        test.set_terminator(Instr::CondBranch {
                            cond: matches,
                            then_block: arm_id,
                            else_block: next_id,
                        });
                    }
                    _ if matches!(scrut_ty, Ty::Named(enum_name, _)
                        if self.enum_variant_tag(enum_name, name).is_some()) =>
                    {
                        let tag = self.fresh_value();
                        test.add_instr(Instr::EnumTag {
                            dst: tag,
                            src: scrut_val,
                        });
                        let expected = self.fresh_value();
                        let idx = match scrut_ty {
                            Ty::Named(enum_name, _) => {
                                self.enum_variant_tag(enum_name, name).unwrap_or(0)
                            }
                            _ => 0,
                        };
                        test.add_instr(Instr::Const {
                            dst: expected,
                            value: ConstValue::Int(idx as i128),
                            ty: NirTy::new(Ty::Int, self.mode),
                        });
                        let t = self.fresh_value();
                        test.add_instr(Instr::ICmp {
                            dst: t,
                            op: CmpOp::Eq,
                            lhs: tag,
                            rhs: expected,
                        });
                        test.set_terminator(Instr::CondBranch {
                            cond: t,
                            then_block: arm_id,
                            else_block: next_id,
                        });
                    }
                    // Unknown variant or impossible arity (e.g. bare `Some`
                    // with no subpattern): never matches. Typeck should have
                    // rejected it; fall through rather than mis-firing.
                    _ => {
                        test.set_terminator(Instr::Branch { target: next_id });
                    }
                }
            }
        }
    }

    /// Bind an arm pattern's names for the arm body. Payloads come from
    /// indexed field extraction; a bare identifier aliases the whole
    /// scrutinee value via a Move into a fresh slot (never by aliasing
    /// the scrutinee register itself, so later assignment can't corrupt
    /// it). Mirrors the interpreter's binding table.
    fn bind_pattern(
        &mut self,
        pattern: &TypedPattern,
        scrut_val: ValueId,
        scrut_ty: &Ty,
        block: &mut crate::nir::module::Block,
    ) {
        match pattern {
            TypedPattern::Ident(name) => {
                let dst = self.fresh_value();
                block.add_instr(Instr::Move {
                    dst,
                    src: scrut_val,
                });
                self.local_values.insert(name.clone(), dst);
            }
            TypedPattern::Wildcard | TypedPattern::Literal(_) => {}
            TypedPattern::Variant(name, subs) => {
                let is_prelude_ctor = matches!(name.as_str(), "Some" | "Ok" | "Err");
                let enum_name = match scrut_ty {
                    Ty::Named(enum_name, _) => Some(enum_name.as_str()),
                    _ => None,
                };
                let is_user_variant = enum_name
                    .and_then(|enum_name| self.enum_variant_tag(enum_name, name))
                    .is_some();
                if (is_prelude_ctor && subs.len() == 1) || is_user_variant {
                    for (i, sub) in subs.iter().enumerate() {
                        let payload_ty = match (scrut_ty, name.as_str()) {
                            (Ty::Option(inner), "Some") => inner.as_ref().clone(),
                            (Ty::Result(ok, _), "Ok") => ok.as_ref().clone(),
                            (Ty::Result(_, err), "Err") => err.as_ref().clone(),
                            _ => enum_name
                                .and_then(|enum_name| {
                                    self.enum_payload_types_by_qualified
                                        .get(&(enum_name.to_string(), name.clone()))
                                })
                                .and_then(|types| types.get(i))
                                .cloned()
                                .unwrap_or(Ty::Unknown),
                        };
                        let payload = self.fresh_value();
                        block.add_instr(Instr::EnumPayload {
                            dst: payload,
                            src: scrut_val,
                            index: i as u32,
                            ty: NirTy::new(payload_ty, self.mode),
                        });
                        self.bind_pattern_leaf(sub, payload, block);
                    }
                }
                // `None`, arity-mismatched and unknown variants bind nothing
                // (their arms are unreachable or payload-less by the same
                // rules the test above enforces).
            }
        }
    }

    /// Bind a single (non-composite-position) subpattern to an extracted
    /// payload value.
    fn bind_pattern_leaf(
        &mut self,
        pattern: &TypedPattern,
        payload: ValueId,
        block: &mut crate::nir::module::Block,
    ) {
        match pattern {
            TypedPattern::Ident(name) => {
                let dst = self.fresh_value();
                block.add_instr(Instr::Move { dst, src: payload });
                self.local_values.insert(name.clone(), dst);
            }
            TypedPattern::Wildcard => {}
            _ => {
                // Literal and nested-variant subpatterns (e.g.
                // `Circle(0)`): valid code with no lowering yet. Fail
                // loudly (compiler ICE with a pointer) rather than
                // silently miscompiling; see NIR.md §6.
                unimplemented!("non-identifier match subpattern in NIR lowering (see NIR.md §6)");
            }
        }
    }

    fn lit_to_const(lit: &TypedLit) -> ConstValue {
        match lit {
            TypedLit::Int(v) => ConstValue::Int(*v),
            TypedLit::Float(v) => ConstValue::Float(*v),
            TypedLit::Bool(v) => ConstValue::Bool(*v),
            TypedLit::Char(v) => ConstValue::Char(*v),
            TypedLit::String(v) => ConstValue::String(v.clone()),
            TypedLit::Null => ConstValue::Null,
        }
    }

    fn lower_closure(
        &mut self,
        params: &[String],
        typed_captures: &[crate::hir::items::TypedCapture],
        legacy_implicit_captures: bool,
        body: &TypedExpr,
        ty: Ty,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        let captures: Vec<(String, ValueId, NirTy)> = if legacy_implicit_captures {
            self.local_values
                .iter()
                .filter(|(name, _)| !params.contains(name))
                .map(|(name, value)| (name.clone(), *value, NirTy::new(Ty::Unknown, self.mode)))
                .collect()
        } else {
            let mut captures = Vec::with_capacity(typed_captures.len());
            for capture in typed_captures {
                let Some(value) = self.local_values.get(&capture.name).copied() else {
                    continue;
                };
                let captured_value = match capture.mode {
                    crate::ast::CaptureMode::Value => value,
                    crate::ast::CaptureMode::Shared
                        if matches!(&capture.source_ty, Ty::Reference(_, _)) =>
                    {
                        value
                    }
                    crate::ast::CaptureMode::Shared | crate::ast::CaptureMode::Mutable => {
                        if let Some(pointer) = self.addressed_locals.get(&capture.name).copied() {
                            pointer
                        } else {
                            let pointer = self.fresh_value();
                            nir_block.add_instr(Instr::StackAlloc {
                                dst: pointer,
                                ty: NirTy::new(capture.source_ty.clone(), self.mode),
                            });
                            nir_block.add_instr(Instr::Store {
                                val: value,
                                ptr: pointer,
                            });
                            self.addressed_locals.insert(capture.name.clone(), pointer);
                            pointer
                        }
                    }
                };
                captures.push((
                    capture.name.clone(),
                    captured_value,
                    NirTy::new(capture.ty.clone(), self.mode),
                ));
            }
            captures
        };

        let func_id = self.module.new_func_id();
        let synthetic_name = format!("__closure_{}", func_id.0);
        let closure_param_tys = match &ty {
            Ty::Fn(param_tys, _) if param_tys.len() == params.len() => param_tys.clone(),
            _ => vec![Ty::Unknown; params.len()],
        };
        let mut signature_params = Vec::new();
        // Native closures use a stable, opaque environment pointer as the
        // first argument.  The environment is owned by the closure handle.
        signature_params.push(NirTy::new(
            Ty::Pointer(Box::new(Ty::Unit), false),
            self.mode,
        ));
        signature_params.extend(
            closure_param_tys
                .iter()
                .cloned()
                .map(|ty| NirTy::new(ty, self.mode)),
        );
        let ret_ty = NirTy::new(body.ty.clone(), self.mode);
        let sig = FuncSig::new(signature_params, ret_ty, self.mode);

        let mut closure_block = crate::nir::module::Block::new(self.module.new_block_id());
        let old_locals = self.local_values.clone();
        let old_addressed_locals = self.addressed_locals.clone();
        let old_next = self.next_local_index;
        let old_value_spans = std::mem::take(&mut self.value_spans);
        self.next_local_index = 0;
        self.local_values.clear();
        self.addressed_locals.clear();
        let mut captured_values = Vec::new();
        let env_dst = ValueId(0);
        closure_block.params.push((
            env_dst,
            NirTy::new(Ty::Pointer(Box::new(Ty::Unit), false), self.mode),
        ));
        for (index, (name, _, ty)) in captures.iter().enumerate() {
            let dst = ValueId((params.len() + index + 1) as u32);
            closure_block.add_instr(Instr::ClosureEnvGet {
                dst,
                env: env_dst,
                index: index as u32,
                ty: ty.clone(),
            });
            self.local_values.insert(name.clone(), dst);
        }
        for (index, (param, param_ty)) in params.iter().zip(&closure_param_tys).enumerate() {
            let dst = ValueId((index + 1) as u32);
            closure_block
                .params
                .push((dst, NirTy::new(param_ty.clone(), self.mode)));
            self.local_values.insert(param.clone(), dst);
        }
        self.next_local_index = (captures.len() + params.len() + 1) as u32;

        self.resource_scopes.push(Vec::new());
        let result = self.lower_expr(body, &mut closure_block);
        self.emit_resource_retain(result, scope_resource(&body.ty), &mut closure_block);
        self.emit_resource_cleanups_from(self.resource_scopes.len() - 1, &mut closure_block);
        self.resource_scopes.pop();
        closure_block.set_terminator(Instr::Return { val: Some(result) });

        let mut nir_func = crate::nir::module::NirFunction::new(
            func_id,
            synthetic_name.clone(),
            sig,
            synthetic_name.clone(),
            false,
        );
        nir_func.add_block(closure_block);
        nir_func.source_spans = std::mem::take(&mut self.value_spans);
        self.module.functions.push(nir_func);
        self.module
            .func_by_name
            .insert(synthetic_name.to_string(), func_id);

        self.local_values = old_locals;
        self.addressed_locals = old_addressed_locals;
        self.next_local_index = old_next;
        self.value_spans = old_value_spans;

        for (_, value, _) in &captures {
            captured_values.push(*value);
        }
        let dst = ValueId(self.next_local_index);
        self.next_local_index += 1;
        nir_block.add_instr(Instr::ClosureNew {
            dst,
            func: func_id,
            captured: captured_values,
            ty: NirTy::new(ty.clone(), self.mode),
        });
        self.track_resource(dst, &ty);
        dst
    }

    fn lower_expr(
        &mut self,
        expr: &crate::hir::items::TypedExpr,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        let value = self.lower_expr_inner(expr, nir_block);
        self.value_spans.insert(value, expr.span.clone());
        value
    }

    fn lower_expr_inner(
        &mut self,
        expr: &crate::hir::items::TypedExpr,
        nir_block: &mut crate::nir::module::Block,
    ) -> ValueId {
        use crate::hir::items::TypedExprKind;
        match &expr.kind {
            TypedExprKind::IntLit(v) => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::Int(*v),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::FloatLit(v) => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::Float(*v),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::BoolLit(v) => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::Bool(*v),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::CharLit(v) => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::Char(*v),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::StringLit(v) => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::String(v.clone()),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Null => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::Null,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::None => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::OptionNone {
                    dst,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Some(inner) => {
                let inner_val = self.lower_expr(inner, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::OptionSome {
                    dst,
                    val: inner_val,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Ok(inner) => {
                let inner_val = self.lower_expr(inner, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::ResultOk {
                    dst,
                    val: inner_val,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Err(inner) => {
                let inner_val = self.lower_expr(inner, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::ResultErr {
                    dst,
                    val: inner_val,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Ident(name) => {
                if let Some(&val) = self.local_values.get(name) {
                    if let Some(ptr) = self.addressed_locals.get(name).copied() {
                        let dst = self.fresh_value();
                        nir_block.add_instr(Instr::Load {
                            dst,
                            src: ptr,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                        dst
                    } else {
                        val
                    }
                } else if let Some(id) = self.static_ids.get(name).copied() {
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::StaticLoad {
                        dst,
                        id,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    });
                    dst
                } else if let Some(constant) = self.const_values.get(name).cloned() {
                    self.lower_expr(&constant, nir_block)
                } else if matches!(&expr.ty, Ty::Fn(_, _))
                    || matches!(
                        &expr.ty,
                        Ty::Named(c_fn, args) if c_fn == "CFunction" && args.len() == 1
                    )
                {
                    if let Some(func) = self
                        .func_infos
                        .iter()
                        .find(|(func_name, _, _)| func_name == name)
                        .map(|(_, func, _)| *func)
                    {
                        let dst = self.fresh_value();
                        nir_block.add_instr(Instr::FuncRef {
                            dst,
                            func,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                        dst
                    } else {
                        let dst = self.fresh_value();
                        nir_block.add_instr(Instr::FuncRef {
                            dst,
                            func: FuncId::UNRESOLVED,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                        dst
                    }
                } else if let Ty::Named(enum_name, _) = &expr.ty {
                    if let Some(tag) = self.enum_variant_tag(enum_name, name) {
                        let tag_val = self.fresh_value();
                        nir_block.add_instr(Instr::Const {
                            dst: tag_val,
                            value: ConstValue::Int(tag as i128),
                            ty: NirTy::new(Ty::Int, self.mode),
                        });
                        let dst = self.fresh_value();
                        nir_block.add_instr(Instr::EnumNew {
                            dst,
                            tag: tag_val,
                            fields: Vec::new(),
                            ty: NirTy::new(enum_expression_type(&expr.ty, enum_name), self.mode),
                        });
                        dst
                    } else {
                        self.fresh_value()
                    }
                } else {
                    self.fresh_value()
                }
            }
            TypedExprKind::Call { callee, args } => {
                if let TypedExprKind::Member { object, field } = &callee.kind {
                    if field == "push" && args.len() == 1 && matches!(&object.ty, Ty::List(_)) {
                        let source = self.lower_expr(object, nir_block);
                        let value = self.lower_expr(&args[0], nir_block);
                        let appended = self.fresh_value();
                        nir_block.add_instr(Instr::ListAppend {
                            dst: appended,
                            src: source,
                            value,
                            element_ty: NirTy::new(args[0].ty.clone(), self.mode),
                        });
                        if let TypedExprKind::Ident(name) = &object.kind {
                            self.local_values.insert(name.clone(), appended);
                        }
                        let unit = self.fresh_value();
                        nir_block.add_instr(Instr::Const {
                            dst: unit,
                            value: ConstValue::Unit,
                            ty: NirTy::new(Ty::Unit, self.mode),
                        });
                        return unit;
                    }
                }

                let arg_vals: Vec<ValueId> =
                    args.iter().map(|a| self.lower_expr(a, nir_block)).collect();
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;

                if let TypedExprKind::Ident(name) = &callee.kind {
                    if args.is_empty() {
                        if let Ty::Named(enum_name, _) = &expr.ty {
                            if let Some(tag) = self.enum_variant_tag(enum_name, name) {
                                let tag_dst = self.fresh_value();
                                nir_block.add_instr(Instr::Const {
                                    dst: tag_dst,
                                    value: ConstValue::Int(tag as i128),
                                    ty: NirTy::new(Ty::Int, self.mode),
                                });
                                nir_block.add_instr(Instr::EnumNew {
                                    dst,
                                    tag: tag_dst,
                                    fields: Vec::new(),
                                    ty: NirTy::new(
                                        enum_expression_type(&expr.ty, enum_name),
                                        self.mode,
                                    ),
                                });
                                return dst;
                            }
                        }
                    }
                }

                if matches!(&callee.kind, TypedExprKind::Ident(name) if name == "list_append_builtin")
                    && arg_vals.len() == 2
                {
                    nir_block.add_instr(Instr::ListAppend {
                        dst,
                        src: arg_vals[0],
                        value: arg_vals[1],
                        element_ty: NirTy::new(args[1].ty.clone(), self.mode),
                    });
                    return dst;
                }

                if let TypedExprKind::Ident(name) = &callee.kind {
                    if matches!(&callee.ty, Ty::Fn(_, _))
                        || matches!(
                            &callee.ty,
                            Ty::Named(c_fn, args) if c_fn == "CFunction" && args.len() == 1
                        )
                    {
                        if let Some(func_ptr) = self.local_values.get(name).copied() {
                            if matches!(self.mode, crate::nir::types::Mode::Native) {
                                nir_block.add_instr(Instr::ClosureCall {
                                    dst,
                                    closure: func_ptr,
                                    args: arg_vals,
                                    ret_ty: NirTy::new(expr.ty.clone(), self.mode),
                                });
                                self.track_resource(dst, &expr.ty);
                            } else {
                                nir_block.add_instr(Instr::CallIndirect {
                                    dst,
                                    func_ptr,
                                    args: arg_vals,
                                    ret_ty: NirTy::new(expr.ty.clone(), self.mode),
                                });
                            }
                            return dst;
                        }
                    }
                }

                if let TypedExprKind::Ident(name) = &callee.kind {
                    if name == "print" || name == "println" {
                        let print_val = arg_vals.first().copied().unwrap_or(ValueId(0));
                        // The distinction is real and was being dropped
                        // here: both names produced the same instruction,
                        // so `println` on the VM path lost its trailing
                        // newline. `print` must stay newline-free.
                        let newline = name == "println";
                        nir_block.add_instr(Instr::Print {
                            val: print_val,
                            newline,
                        });
                        nir_block.add_instr(Instr::Const {
                            dst,
                            value: ConstValue::Unit,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                        return dst;
                    }
                    if name == "assert" {
                        let condition = arg_vals.first().copied().unwrap_or(ValueId(0));
                        let fail_id = self.module.new_block_id();
                        let continuation_id = self.module.new_block_id();
                        nir_block.set_terminator(Instr::CondBranch {
                            cond: condition,
                            then_block: continuation_id,
                            else_block: fail_id,
                        });
                        let mut fail = crate::nir::module::Block::new(fail_id);
                        fail.set_terminator(Instr::Unreachable);
                        self.add_block_to_current_func(fail);
                        self.split_current_block(
                            nir_block,
                            crate::nir::module::Block::new(continuation_id),
                        );
                        nir_block.add_instr(Instr::Const {
                            dst,
                            value: ConstValue::Unit,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                        return dst;
                    }
                    // Phase 5/M4 host-IO builtins: one instruction per
                    // builtin (see `instr.rs`'s Host I/O section). Arity
                    // is checked by typeck (E0200); a missing arg here
                    // means an already-reported error, so the helper
                    // falls back to a zero-valued default rather than
                    // panicking the backend.
                    if let Some(host) =
                        self.lower_host_builtin(name, &arg_vals, args, &expr.ty, dst, nir_block)
                    {
                        return host;
                    }
                    // UI-S0 (ARC runtime): managed-mode builtins
                    if let Some(managed) =
                        self.lower_managed_builtin(name, &arg_vals, &expr.ty, dst, nir_block)
                    {
                        return managed;
                    }
                }

                let func_id = if let TypedExprKind::Ident(name) = &callee.kind {
                    self.func_infos
                        .iter()
                        .find(|(n, _, _)| n == name)
                        .map(|(_, id, _)| *id)
                        // Unresolved callee (e.g. a method/member call the
                        // resolver/typeck let through, like `String.starts_with`
                        // on a value type with no lowering support yet) must
                        // NOT silently fall back to FuncId(0) — id 0 is a real,
                        // arbitrary function (whichever the source declares
                        // first), so that fallback used to make the VM quietly
                        // call the wrong function, sometimes recursing into
                        // itself and stack-overflowing instead of reporting a
                        // proper error. FuncId::UNRESOLVED is never assigned by
                        // `new_func_id`, so the VM's `get_function_by_id` lookup
                        // cleanly fails with `VmError::FunctionNotFound`.
                        .unwrap_or(FuncId::UNRESOLVED)
                } else {
                    FuncId::UNRESOLVED
                };
                nir_block.add_instr(Instr::Call {
                    dst,
                    func: func_id,
                    args: arg_vals,
                    ret_ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                self.track_resource(dst, &expr.ty);
                dst
            }
            TypedExprKind::LayoutOf { ty, alignment } => {
                let dst = self.fresh_value();
                nir_block.add_instr(Instr::LayoutOf {
                    dst,
                    ty: ty.clone(),
                    alignment: *alignment,
                });
                dst
            }
            // `&&` / `||` are short-circuiting (matches interp::eval_binop's explicit
            // special-case) and MUST be lowered as control flow, not a value-level
            // instruction — the previous catch-all silently mapped both to
            // `icmp eq lhs, rhs`, which is wrong at (false,false) for `&&` (should be
            // false, ICmp Eq gives true) and at (false,false) for `||` (should be
            // false, ICmp Eq gives true). Handled before the generic arithmetic/
            // comparison dispatch, mirroring the interpreter's eval_binop structure
            // exactly (short-circuit check happens first there too).
            TypedExprKind::BinOp {
                op: crate::ast::BinOp::And,
                left,
                right,
            } => {
                self.lower_short_circuit(left, right, /*is_and=*/ true, expr, nir_block)
            }
            TypedExprKind::BinOp {
                op: crate::ast::BinOp::Or,
                left,
                right,
            } => {
                self.lower_short_circuit(left, right, /*is_and=*/ false, expr, nir_block)
            }
            TypedExprKind::BinOp { op, left, right } => {
                let lhs = self.lower_expr(left, nir_block);
                let rhs = self.lower_expr(right, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                match op {
                    crate::ast::BinOp::Add if left.ty.is_raw_ptr() && right.ty.is_integer() => {
                        nir_block.add_instr(Instr::PointerOffset {
                            dst,
                            base: lhs,
                            elements: rhs,
                            subtract: false,
                            pointer_ty: NirTy::new(left.ty.clone(), self.mode),
                        })
                    }
                    crate::ast::BinOp::Sub if left.ty.is_raw_ptr() && right.ty.is_integer() => {
                        nir_block.add_instr(Instr::PointerOffset {
                            dst,
                            base: lhs,
                            elements: rhs,
                            subtract: true,
                            pointer_ty: NirTy::new(left.ty.clone(), self.mode),
                        })
                    }
                    crate::ast::BinOp::Sub if left.ty.is_raw_ptr() && right.ty.is_raw_ptr() => {
                        nir_block.add_instr(Instr::PointerDifference {
                            dst,
                            lhs,
                            rhs,
                            pointer_ty: NirTy::new(left.ty.clone(), self.mode),
                        })
                    }
                    crate::ast::BinOp::Add => nir_block.add_instr(Instr::Add {
                        dst,
                        lhs,
                        rhs,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    }),
                    crate::ast::BinOp::Sub => nir_block.add_instr(Instr::Sub {
                        dst,
                        lhs,
                        rhs,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    }),
                    crate::ast::BinOp::Mul => nir_block.add_instr(Instr::Mul {
                        dst,
                        lhs,
                        rhs,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    }),
                    crate::ast::BinOp::Div => nir_block.add_instr(Instr::Div {
                        dst,
                        lhs,
                        rhs,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    }),
                    crate::ast::BinOp::Rem => nir_block.add_instr(Instr::Rem {
                        dst,
                        lhs,
                        rhs,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    }),
                    crate::ast::BinOp::BitAnd
                    | crate::ast::BinOp::BitOr
                    | crate::ast::BinOp::BitXor
                    | crate::ast::BinOp::Shl
                    | crate::ast::BinOp::Shr => {
                        let op = match op {
                            crate::ast::BinOp::BitAnd => BitwiseOp::And,
                            crate::ast::BinOp::BitOr => BitwiseOp::Or,
                            crate::ast::BinOp::BitXor => BitwiseOp::Xor,
                            crate::ast::BinOp::Shl => BitwiseOp::Shl,
                            crate::ast::BinOp::Shr => BitwiseOp::Shr,
                            _ => unreachable!(),
                        };
                        nir_block.add_instr(Instr::Bitwise {
                            dst,
                            op,
                            lhs,
                            rhs,
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                    }
                    crate::ast::BinOp::Eq
                    | crate::ast::BinOp::Ne
                    | crate::ast::BinOp::Lt
                    | crate::ast::BinOp::Le
                    | crate::ast::BinOp::Gt
                    | crate::ast::BinOp::Ge => {
                        nir_block.add_instr(Instr::ICmp {
                            dst,
                            op: match op {
                                crate::ast::BinOp::Eq => CmpOp::Eq,
                                crate::ast::BinOp::Ne => CmpOp::Ne,
                                crate::ast::BinOp::Lt => CmpOp::Lt,
                                crate::ast::BinOp::Le => CmpOp::Le,
                                crate::ast::BinOp::Gt => CmpOp::Gt,
                                crate::ast::BinOp::Ge => CmpOp::Ge,
                                _ => unreachable!(),
                            },
                            lhs,
                            rhs,
                        });
                    }
                    // And/Or are handled above, before this arm is ever reached.
                    // Range/RangeInclusive as a BinOp (rather than the dedicated
                    // ast::Expr::Range production) and Coalesce (dedicated
                    // TypedExprKind::Coalesce, never reaches here) have no lowering
                    // yet — fail loudly rather than silently emitting a wrong ICmp,
                    // per NIR.md §4's "no silent recovery" discipline.
                    other => unreachable!(
                        "BinOp {:?} has no NIR lowering (see NIR.md §6 / landmine (b))",
                        other
                    ),
                };
                dst
            }
            TypedExprKind::UnaryOp { op, operand } => match op {
                crate::ast::UnaryOp::AddressOf
                | crate::ast::UnaryOp::AddressOfMut
                | crate::ast::UnaryOp::RawAddressOf
                | crate::ast::UnaryOp::RawAddressOfMut => {
                    if let TypedExprKind::Ident(name) = &operand.kind {
                        if let Some(ptr) = self.addressed_locals.get(name).copied() {
                            return ptr;
                        }
                        let Some(value) = self.local_values.get(name).copied() else {
                            return self.fresh_value();
                        };
                        let ptr = self.fresh_value();
                        nir_block.add_instr(Instr::StackAlloc {
                            dst: ptr,
                            ty: NirTy::new(operand.ty.clone(), self.mode),
                        });
                        nir_block.add_instr(Instr::Store { val: value, ptr });
                        self.addressed_locals.insert(name.clone(), ptr);
                        ptr
                    } else {
                        let value = self.lower_expr(operand, nir_block);
                        let ptr = self.fresh_value();
                        nir_block.add_instr(Instr::StackAlloc {
                            dst: ptr,
                            ty: NirTy::new(operand.ty.clone(), self.mode),
                        });
                        nir_block.add_instr(Instr::Store { val: value, ptr });
                        ptr
                    }
                }
                crate::ast::UnaryOp::Deref => {
                    let ptr = self.lower_expr(operand, nir_block);
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::Load {
                        dst,
                        src: ptr,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    });
                    dst
                }
                crate::ast::UnaryOp::Neg => {
                    let src = self.lower_expr(operand, nir_block);
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::Neg {
                        dst,
                        src,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    });
                    dst
                }
                crate::ast::UnaryOp::Not => {
                    let src = self.lower_expr(operand, nir_block);
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::Not { dst, src });
                    dst
                }
                crate::ast::UnaryOp::BitNot => {
                    let src = self.lower_expr(operand, nir_block);
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::BitNot {
                        dst,
                        src,
                        ty: NirTy::new(expr.ty.clone(), self.mode),
                    });
                    dst
                }
                crate::ast::UnaryOp::Await => {
                    let src = self.lower_expr(operand, nir_block);
                    let dst = self.fresh_value();
                    nir_block.add_instr(Instr::Move { dst, src });
                    dst
                }
                crate::ast::UnaryOp::Spawn => {
                    unreachable!(
                        "`spawn` reached NIR lowering before structured task-group support"
                    )
                }
            },
            TypedExprKind::Cast(operand) => {
                let src = self.lower_expr(operand, nir_block);
                let dst = self.fresh_value();
                nir_block.add_instr(Instr::Cast {
                    dst,
                    src,
                    from_ty: NirTy::new(operand.ty.clone(), self.mode),
                    to_ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Member { object, field } => {
                let obj_val = self.lower_expr(object, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                // Collection lengths use dedicated lowering; fixed arrays
                // have a compile-time length. Other members remain field
                // accesses, including a struct's declared `length` field.
                match (&object.ty, field.as_str()) {
                    (Ty::FixedArray(_, length), "length") => {
                        nir_block.add_instr(Instr::Const {
                            dst,
                            value: ConstValue::Int(*length as i128),
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                    }
                    (Ty::List(_) | Ty::String | Ty::Tuple(_), "length") => {
                        nir_block.add_instr(Instr::ListLen { dst, src: obj_val });
                    }
                    _ => {
                        nir_block.add_instr(Instr::FieldGet {
                            dst,
                            obj: obj_val,
                            field: field.clone(),
                            ty: NirTy::new(expr.ty.clone(), self.mode),
                        });
                    }
                }
                dst
            }
            // `expr?` — early-return None/Err, otherwise unwrap.
            //
            // Control-flow shape (all blocks terminated; the continue block
            // is swapped into `*nir_block` so later code keeps emitting
            // there — see `split_current_block`):
            //
            //   current:  ...; src = <inner>; cond_branch src -> continue | early
            //   early:    none = option_none | err = result_err(payload(src));
            //             early_return ...
            //   continue: dst = try_unwrap src; ...
            //
            // Branching uses truthiness of the Option/Result value itself
            // (Some/Ok are truthy, None/Err falsy), matching the
            // interpreter. `TryUnwrap` in `continue` is infallible by
            // construction; the VM traps if it ever sees None/Err there.
            TypedExprKind::Try(inner) => {
                let src = self.lower_expr(inner, nir_block);
                let is_result = matches!(inner.ty, Ty::Result(_, _));

                let continue_id = self.module.new_block_id();
                let early_id = self.module.new_block_id();
                nir_block.set_terminator(Instr::CondBranch {
                    cond: src,
                    then_block: continue_id,
                    else_block: early_id,
                });

                let mut early = crate::nir::module::Block::new(early_id);
                if is_result {
                    let payload = self.fresh_value();
                    let error_ty = match &inner.ty {
                        Ty::Result(_, error) => error.as_ref().clone(),
                        _ => unreachable!("result propagation requires a Result operand"),
                    };
                    early.add_instr(Instr::EnumPayload {
                        dst: payload,
                        src,
                        index: 0,
                        ty: NirTy::new(error_ty, self.mode),
                    });
                    let err_val = self.fresh_value();
                    early.add_instr(Instr::ResultErr {
                        dst: err_val,
                        val: payload,
                        ty: NirTy::new(inner.ty.clone(), self.mode),
                    });
                    early.set_terminator(Instr::EarlyReturn { val: err_val });
                } else {
                    let none_val = self.fresh_value();
                    early.add_instr(Instr::OptionNone {
                        dst: none_val,
                        ty: NirTy::new(inner.ty.clone(), self.mode),
                    });
                    early.set_terminator(Instr::EarlyReturn { val: none_val });
                }
                self.add_block_to_current_func(early);

                let mut cont = crate::nir::module::Block::new(continue_id);
                let dst = self.fresh_value();
                cont.add_instr(Instr::TryUnwrap {
                    dst,
                    src,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                self.split_current_block(nir_block, cont);
                dst
            }
            // `l ?? r` — short-circuiting coalesce over Option.
            //
            // Shape: current evaluates `l` only, then branches; `r` is
            // evaluated solely in the else block (matching the interpreter,
            // which never touches `r` when `l` is Some). The merge block is
            // swapped into `*nir_block` so later code keeps emitting there.
            //
            //   current:  ...; left = <l>; cond_branch left -> unwrap | else
            //   unwrap:   u = try_unwrap left; branch merge
            //   else:     rv = <r>; dst = move rv; branch merge
            //   merge:    dst = phi [(u, unwrap), (rv, else)]; ...
            TypedExprKind::Coalesce { left, right } => {
                let left_val = self.lower_expr(left, nir_block);

                let unwrap_id = self.module.new_block_id();
                let else_id = self.module.new_block_id();
                let merge_id = self.module.new_block_id();

                // Lower the else side first: `right` is arbitrary code that
                // may itself split blocks (swapping the temp's identity), so
                // the id used by the branch/Phi below is re-read afterwards.
                // (`unwrap` needs no such treatment: TryUnwrap is atomic.)
                let dst = self.fresh_value();
                let mut else_block = crate::nir::module::Block::new(else_id);
                let right_val = self.lower_expr(right, &mut else_block);
                let else_actual = else_block.id;
                else_block.add_instr(Instr::Move {
                    dst,
                    src: right_val,
                });
                else_block.set_terminator(Instr::Branch { target: merge_id });
                self.add_block_to_current_func(else_block);

                let mut unwrap = crate::nir::module::Block::new(unwrap_id);
                let unwrapped = self.fresh_value();
                unwrap.add_instr(Instr::TryUnwrap {
                    dst: unwrapped,
                    src: left_val,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                unwrap.set_terminator(Instr::Branch { target: merge_id });
                self.add_block_to_current_func(unwrap);

                nir_block.set_terminator(Instr::CondBranch {
                    cond: left_val,
                    then_block: unwrap_id,
                    else_block: else_actual,
                });

                let mut merge = crate::nir::module::Block::new(merge_id);
                merge.add_instr(Instr::Phi {
                    dst,
                    incoming: vec![(unwrapped, unwrap_id), (right_val, else_actual)],
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                self.split_current_block(nir_block, merge);
                dst
            }
            TypedExprKind::StringInterp(parts) => {
                let mut result_val: Option<ValueId> = None;
                for part in parts {
                    match part {
                        crate::hir::items::TypedInterpPart::Literal(s) => {
                            let str_val = ValueId(self.next_local_index);
                            self.next_local_index += 1;
                            nir_block.add_instr(Instr::Const {
                                dst: str_val,
                                value: ConstValue::String(s.clone()),
                                ty: NirTy::new(Ty::String, self.mode),
                            });
                            if let Some(existing) = result_val {
                                let new_result = ValueId(self.next_local_index);
                                self.next_local_index += 1;
                                nir_block.add_instr(Instr::Add {
                                    dst: new_result,
                                    lhs: existing,
                                    rhs: str_val,
                                    ty: NirTy::new(Ty::String, self.mode),
                                });
                                result_val = Some(new_result);
                            } else {
                                result_val = Some(str_val);
                            }
                        }
                        crate::hir::items::TypedInterpPart::Expr(e) => {
                            let expr_val = self.lower_expr(e, nir_block);
                            let str_val = ValueId(self.next_local_index);
                            self.next_local_index += 1;
                            nir_block.add_instr(Instr::ToString {
                                dst: str_val,
                                src: expr_val,
                                from_ty: e.ty.clone(),
                            });
                            if let Some(existing) = result_val {
                                let new_result = ValueId(self.next_local_index);
                                self.next_local_index += 1;
                                nir_block.add_instr(Instr::Add {
                                    dst: new_result,
                                    lhs: existing,
                                    rhs: str_val,
                                    ty: NirTy::new(Ty::String, self.mode),
                                });
                                result_val = Some(new_result);
                            } else {
                                result_val = Some(str_val);
                            }
                        }
                    }
                }
                result_val.unwrap_or_else(|| {
                    let dst = ValueId(self.next_local_index);
                    self.next_local_index += 1;
                    nir_block.add_instr(Instr::Const {
                        dst,
                        value: ConstValue::String(String::new()),
                        ty: NirTy::new(Ty::String, self.mode),
                    });
                    dst
                })
            }
            TypedExprKind::Tuple(items) => {
                let field_vals: Vec<ValueId> = items
                    .iter()
                    .map(|e| self.lower_expr(e, nir_block))
                    .collect();
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::StructNew {
                    dst,
                    fields: field_vals,
                    field_names: vec![],
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::List(items) => {
                let mut field_vals: Vec<ValueId> = Vec::new();
                for item in items {
                    field_vals.push(self.lower_expr(item, nir_block));
                }
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::StructNew {
                    dst,
                    fields: field_vals,
                    field_names: vec![],
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Index { object, index } => {
                let obj_val = self.lower_expr(object, nir_block);
                let idx_val = self.lower_expr(index, nir_block);
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::ListIndex {
                    dst,
                    src: obj_val,
                    index: idx_val,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                // NOTE: `for x in a..b` / `for x in a..=b` never reaches this
                // arm — `TypedStmtKind::For` lowering special-cases a
                // directly-written Range iterable below to avoid the
                // ListLen/ListIndex path (a Range isn't a List, so it can't
                // go through that machinery). This arm only fires when a
                // Range is used in a non-for-iterable position (e.g. bound
                // to a `let`) — there is no `Ty::Range`/`VmValue::Range`
                // wiring yet (typeck assigns `Ty::Unknown` to Range
                // expressions — see typeck/mod.rs's `Expr::Range` arm), so
                // this still degrades to a plain struct-shaped value rather
                // than a real VmValue::Range. Previously `inclusive` was
                // discarded entirely (`inclusive: _`), making `1..5` and
                // `1..=5` indistinguishable once lowered; it is now
                // preserved as a third field so the data survives even
                // though nothing downstream interprets it yet.
                let start_val = self.lower_expr(start, nir_block);
                let end_val = self.lower_expr(end, nir_block);
                let inclusive_val = self.fresh_value();
                nir_block.add_instr(Instr::Const {
                    dst: inclusive_val,
                    value: ConstValue::Bool(*inclusive),
                    ty: NirTy::new(Ty::Bool, self.mode),
                });
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::StructNew {
                    dst,
                    fields: vec![start_val, end_val, inclusive_val],
                    field_names: vec![
                        "start".to_string(),
                        "end".to_string(),
                        "inclusive".to_string(),
                    ],
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            // `if` expression: same convergence discipline as the
            // statement form (merge swapped into `*nir_block`), but the
            // value always flows (expression position guarantees it).
            TypedExprKind::IfExpr {
                condition,
                then_expr,
                else_expr,
            } => {
                let cond_val = self.lower_expr(condition, nir_block);
                let then_block = self.module.new_block_id();
                let else_block = self.module.new_block_id();
                let merge_block = self.module.new_block_id();

                let mut then_nir_block = crate::nir::module::Block::new(then_block);
                let then_val = self.lower_expr(then_expr, &mut then_nir_block);
                // Guarded: a nested empty match can leave Unreachable here;
                // never overwrite an existing terminator.
                if !then_nir_block.has_terminator() {
                    then_nir_block.set_terminator(Instr::Branch {
                        target: merge_block,
                    });
                }
                let then_actual = then_nir_block.id;
                self.add_block_to_current_func(then_nir_block);

                let mut else_nir_block = crate::nir::module::Block::new(else_block);
                let else_val = if let Some(e) = else_expr {
                    self.lower_expr(e, &mut else_nir_block)
                } else {
                    // No else: Unit. A *defined* Unit const — the old code
                    // used a bare unallocated id that a later allocation
                    // could silently reuse for another value.
                    let unit = self.fresh_value();
                    else_nir_block.add_instr(Instr::Const {
                        dst: unit,
                        value: ConstValue::Unit,
                        ty: NirTy::new(Ty::Unit, self.mode),
                    });
                    unit
                };
                if !else_nir_block.has_terminator() {
                    else_nir_block.set_terminator(Instr::Branch {
                        target: merge_block,
                    });
                }
                let else_actual = else_nir_block.id;
                self.add_block_to_current_func(else_nir_block);

                nir_block.set_terminator(Instr::CondBranch {
                    cond: cond_val,
                    then_block: then_actual,
                    else_block: else_actual,
                });

                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                let mut merge_nir_block = crate::nir::module::Block::new(merge_block);
                merge_nir_block.add_instr(Instr::Phi {
                    dst,
                    incoming: vec![(then_val, then_actual), (else_val, else_actual)],
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                self.split_current_block(nir_block, merge_nir_block);
                dst
            }
            // Match expression: identical to statement match, except the
            // merged value is always needed (fallback Unit when no arm can
            // flow, e.g. empty arm list).
            TypedExprKind::MatchExpr { scrutinee, arms } => {
                let scrut_val = self.lower_expr(scrutinee, nir_block);
                match self.lower_match(scrut_val, &scrutinee.ty, arms, &expr.ty, nir_block) {
                    Some(v) => v,
                    None => self.unit_value(nir_block),
                }
            }
            TypedExprKind::EnumVariant { enum_name, variant } => {
                let tag = self.enum_variant_tag(enum_name, variant).unwrap_or(0);
                let tag_dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst: tag_dst,
                    value: ConstValue::Int(tag as i128),
                    ty: NirTy::new(Ty::Int, self.mode),
                });
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::EnumNew {
                    dst,
                    tag: tag_dst,
                    fields: vec![],
                    ty: NirTy::new(enum_expression_type(&expr.ty, enum_name), self.mode),
                });
                dst
            }
            TypedExprKind::UiToken { name, .. } => {
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::Const {
                    dst,
                    value: ConstValue::String(name.clone()),
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::EnumConstruct {
                enum_name,
                variant,
                payloads,
            } => {
                let tag = self.enum_variant_tag(enum_name, variant).unwrap_or(0);
                let tag_value = self.fresh_value();
                nir_block.add_instr(Instr::Const {
                    dst: tag_value,
                    value: ConstValue::Int(tag as i128),
                    ty: NirTy::new(Ty::Int, self.mode),
                });
                let fields = payloads
                    .iter()
                    .map(|payload| self.lower_expr(payload, nir_block))
                    .collect();
                let dst = self.fresh_value();
                nir_block.add_instr(Instr::EnumNew {
                    dst,
                    tag: tag_value,
                    fields,
                    ty: NirTy::new(enum_expression_type(&expr.ty, enum_name), self.mode),
                });
                dst
            }
            TypedExprKind::StructLit { name: _, fields } => {
                let field_vals: Vec<ValueId> = fields
                    .iter()
                    .map(|(_, e)| self.lower_expr(e, nir_block))
                    .collect();
                let field_names: Vec<String> = fields.iter().map(|(n, _)| n.clone()).collect();
                let dst = ValueId(self.next_local_index);
                self.next_local_index += 1;
                nir_block.add_instr(Instr::StructNew {
                    dst,
                    fields: field_vals,
                    field_names,
                    ty: NirTy::new(expr.ty.clone(), self.mode),
                });
                dst
            }
            TypedExprKind::Spread(inner) => self.lower_expr(inner, nir_block),
            TypedExprKind::Closure {
                params,
                captures,
                legacy_implicit_captures,
                body,
            } => self.lower_closure(
                params,
                captures,
                *legacy_implicit_captures,
                body,
                expr.ty.clone(),
                nir_block,
            ),
        }
    }
}

pub fn lower(module: Module) -> NirModule {
    let ctx = LoweringContext::new(module);
    ctx.lower_module()
}
