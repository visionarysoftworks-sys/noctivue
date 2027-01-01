//! NIR → Cranelift IR lowering — straight-line category only (Phase 3,
//! Step 1: "end-to-end plumbing").
//!
//! Handled here: constants (int/float/bool/unit/string), `Move` aliases,
//! integer/float arithmetic (+ string concat), checked division/remainder,
//! comparisons, `ToString`, intra-module direct/indirect calls, `Print`,
//! `Return`.
//! Control flow (branch/cond_branch/switch/phi), aggregates
//! (struct_new/field_get/…), and managed-mode instructions are explicitly
//! NOT handled — see Step 2 of the Phase 3 plan. Any instruction outside
//! this category reaching this lowerer returns `false` (the driver turns
//! that into a named compile error), never a silently-skipped instruction.
//!
//! Cross-function and runtime references are precomputed by the driver
//! (`FuncRef`s, string-literal `GlobalValue`s) before the builder exists,
//! so this file never touches the module mid-function — Cranelift's
//! `declare_*_in_func` APIs need `&mut Function`, which the builder owns.

use cranelift_codegen::ir::{
    types as clif_types, AbiParam, FuncRef, GlobalValue, InstBuilder, MemFlagsData, Signature,
    StackSlotData, StackSlotKind, Type as ClifType, Value as ClifValue,
};
use cranelift_codegen::isa::CallConv;
use cranelift_frontend::{FunctionBuilder, Variable};
use std::collections::HashMap;

use crate::hir::types::Ty;
use crate::nir::instr::{BitwiseOp, ByteBufferOp, CmpOp, ConstValue, Instr, OrderedCollectionOp};
use crate::nir::types::{FuncId as NirFuncId, ValueId};

/// Fallible native value mapping using the target's ABI pointer type.
pub(crate) fn clif_type_for_opt_with_pointer(ty: &Ty, pointer_type: ClifType) -> Option<ClifType> {
    match ty {
        Ty::Int | Ty::UInt | Ty::String => Some(clif_types::I64),
        Ty::Int8 | Ty::UInt8 => Some(clif_types::I8),
        Ty::Int16 | Ty::UInt16 => Some(clif_types::I16),
        Ty::Int32 | Ty::UInt32 => Some(clif_types::I32),
        Ty::Char => Some(clif_types::I32),
        Ty::Float => Some(clif_types::F64),
        Ty::Float32 => Some(clif_types::F32),
        Ty::Bool => Some(clif_types::I8),
        Ty::Unit => Some(clif_types::I8),
        Ty::Pointer(_, _) | Ty::Reference(_, _) => Some(pointer_type),
        Ty::Fn(_, _) => Some(pointer_type),
        Ty::Named(name, args)
            if (name == "Ptr" && args.len() == 1)
                || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
        {
            Some(pointer_type)
        }
        Ty::Named(_, _) | Ty::List(_) | Ty::Tuple(_) | Ty::Option(_) | Ty::Result(_, _) => {
            Some(clif_types::I64)
        }
        _ => None,
    }
}

pub(crate) fn cast_value(
    builder: &mut FunctionBuilder,
    value: ClifValue,
    from_ty: &Ty,
    to_ty: &Ty,
    pointer_type: ClifType,
) -> Option<ClifValue> {
    let source_ty = clif_type_for_opt_with_pointer(from_ty, pointer_type)?;
    let target_ty = clif_type_for_opt_with_pointer(to_ty, pointer_type)?;
    Some(match (from_ty, to_ty) {
        (from, to) if from.is_float() && to.is_float() => {
            if from_ty.float_width() < to_ty.float_width() {
                builder.ins().fpromote(target_ty, value)
            } else if from_ty.float_width() > to_ty.float_width() {
                builder.ins().fdemote(target_ty, value)
            } else {
                value
            }
        }
        (from, to) if from.is_float() && (to.is_integer() || matches!(to, Ty::Char)) => {
            if to.is_signed_integer() {
                builder.ins().fcvt_to_sint(target_ty, value)
            } else {
                builder.ins().fcvt_to_uint(target_ty, value)
            }
        }
        (from, to) if (from.is_integer() || matches!(from, Ty::Char)) && to.is_float() => {
            if from.is_signed_integer() {
                builder.ins().fcvt_from_sint(target_ty, value)
            } else {
                builder.ins().fcvt_from_uint(target_ty, value)
            }
        }
        _ if source_ty == target_ty => value,
        _ if source_ty.bits() > target_ty.bits() => builder.ins().ireduce(target_ty, value),
        _ if from_ty.is_signed_integer() => builder.ins().sextend(target_ty, value),
        _ => builder.ins().uextend(target_ty, value),
    })
}

/// Maps every Noctivue-level `Ty` this category needs to a Cranelift
/// clif type. `String` is a single `I64` header pointer (see `abi.rs`'s
/// string-model note — the 1:1 ValueId→Value mapping depends on it).
/// Other aggregate/pointer types are out of scope for Step 1 and panic
/// if reached — Step 2 extends this once StackAlloc/Load/Store exist.
pub(crate) fn clif_type_for(ty: &Ty) -> ClifType {
    clif_type_for_with_pointer(ty, clif_types::I64)
}

pub(crate) fn clif_type_for_with_pointer(ty: &Ty, pointer_type: ClifType) -> ClifType {
    match ty {
        Ty::Int | Ty::UInt | Ty::String => clif_types::I64,
        Ty::Int8 | Ty::UInt8 => clif_types::I8,
        Ty::Int16 | Ty::UInt16 => clif_types::I16,
        Ty::Int32 | Ty::UInt32 => clif_types::I32,
        Ty::Char => clif_types::I32,
        Ty::Float => clif_types::F64,
        Ty::Float32 => clif_types::F32,
        Ty::Bool => clif_types::I8,
        Ty::Unit => clif_types::I8, // Unit is represented but never read; matches VmValue::Unit's role as a real, defined value (see NIR.md §4.1 item 9's sibling concern for defined-not-uninitialized values).
        Ty::Pointer(_, _) | Ty::Reference(_, _) => pointer_type,
        Ty::Fn(_, _) => pointer_type,
        Ty::Named(name, args)
            if (name == "Ptr" && args.len() == 1)
                || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
        {
            pointer_type
        }
        Ty::Named(_, _) | Ty::List(_) | Ty::Tuple(_) | Ty::Option(_) | Ty::Result(_, _) => {
            clif_types::I64
        }
        other => unimplemented!(
            "clif_type_for({:?}): aggregate/pointer types belong to Step 2 \
             (StackAlloc/Load/Store) or Step 4 (managed mode) of the Phase 3 \
             plan, not Step 1's straight-line lowering",
            other
        ),
    }
}

/// Pre-declared per-function references to hosted runtime imports.
/// Freestanding compilation leaves these absent; its NIR gate ensures no
/// runtime-dependent instruction can reach the lowerer.
#[derive(Debug, Clone, Copy)]
pub struct RtRefs {
    pub alloc: Option<FuncRef>,
    pub alloc_bytes: Option<FuncRef>,
    pub closure_new: Option<FuncRef>,
    pub closure_release: Option<FuncRef>,
    pub closure_retain: Option<FuncRef>,
    pub closure_func: Option<FuncRef>,
    pub closure_env: Option<FuncRef>,
    pub realloc_bytes: Option<FuncRef>,
    pub free_bytes: Option<FuncRef>,
    pub byte_buffer_op: Option<FuncRef>,
    pub ordered_map_op: Option<FuncRef>,
    pub arc_alloc: Option<FuncRef>,
    pub arc_retain: Option<FuncRef>,
    pub arc_load: Option<FuncRef>,
    pub arc_release: Option<FuncRef>,
    pub weak_create: Option<FuncRef>,
    pub weak_load: Option<FuncRef>,
    pub weak_retain: Option<FuncRef>,
    pub weak_release: Option<FuncRef>,
    pub unowned_create: Option<FuncRef>,
    pub unowned_load: Option<FuncRef>,
    pub unowned_retain: Option<FuncRef>,
    pub unowned_release: Option<FuncRef>,
    pub static_load: Option<FuncRef>,
    pub static_store: Option<FuncRef>,
    pub list_get: Option<FuncRef>,
    pub string_char_at: Option<FuncRef>,
    pub list_append: Option<FuncRef>,
    pub print: Option<FuncRef>,
    pub panic: Option<FuncRef>,
    pub str_from_parts: Option<FuncRef>,
    pub str_from_int: Option<FuncRef>,
    pub str_from_float: Option<FuncRef>,
    pub str_from_bool: Option<FuncRef>,
    pub str_from_char: Option<FuncRef>,
    pub str_concat: Option<FuncRef>,
    pub sleep_ms: Option<FuncRef>,
    pub exit: Option<FuncRef>,
    pub args: Option<FuncRef>,
    pub fs_exists: Option<FuncRef>,
    pub fs_read_bytes: Option<FuncRef>,
    pub fs_write_bytes: Option<FuncRef>,
    pub io_write: Option<FuncRef>,
    pub io_writeln: Option<FuncRef>,
    pub env_set: Option<FuncRef>,
    pub log_emit: Option<FuncRef>,
    pub http_server_register: Option<FuncRef>,
    pub http_server_shutdown: Option<FuncRef>,
    pub checked_sdiv: Option<FuncRef>,
    pub checked_udiv: Option<FuncRef>,
    pub checked_srem: Option<FuncRef>,
    pub checked_urem: Option<FuncRef>,
    pub frem: Option<FuncRef>,
    pub dashboard_echo: Option<FuncRef>,
    pub dashboard_arith: Option<FuncRef>,
}

impl Default for RtRefs {
    fn default() -> Self {
        Self {
            alloc: None,
            alloc_bytes: None,
            closure_new: None,
            closure_release: None,
            closure_retain: None,
            closure_func: None,
            closure_env: None,
            realloc_bytes: None,
            free_bytes: None,
            byte_buffer_op: None,
            ordered_map_op: None,
            arc_alloc: None,
            arc_retain: None,
            arc_load: None,
            arc_release: None,
            weak_create: None,
            weak_load: None,
            weak_retain: None,
            weak_release: None,
            unowned_create: None,
            unowned_load: None,
            unowned_retain: None,
            unowned_release: None,
            static_load: None,
            static_store: None,
            list_get: None,
            string_char_at: None,
            list_append: None,
            print: None,
            panic: None,
            str_from_parts: None,
            str_from_int: None,
            str_from_float: None,
            str_from_bool: None,
            str_from_char: None,
            str_concat: None,
            sleep_ms: None,
            exit: None,
            args: None,
            fs_exists: None,
            fs_read_bytes: None,
            fs_write_bytes: None,
            io_write: None,
            io_writeln: None,
            env_set: None,
            log_emit: None,
            http_server_register: None,
            http_server_shutdown: None,
            checked_sdiv: None,
            checked_udiv: None,
            checked_srem: None,
            checked_urem: None,
            frem: None,
            dashboard_echo: None,
            dashboard_arith: None,
        }
    }
}

/// Per-function lowering context: NIR ValueId -> Cranelift `Variable`,
/// plus the precomputed cross-references the driver resolved up front.
///
/// Values are `Variable`s, NOT a ValueId->Value rebinding map — and that
/// distinction is load-bearing. NIR ids are MUTABLE SLOTS, not SSA
/// values: `Assign` reuses the target's EXISTING id (`Move { dst: v0,
/// src: v15 }` overwrites slot v0 — see `lowering.rs`'s `Assign` arm),
/// exactly like the VM's `frame.locals[dst] = ...`. A rebinding map is
/// correct for straight-line code but silently wrong across back-edges
/// (the header keeps referencing the pre-loop value forever — observed
/// as a hanging `while` binary, since the counter never advances).
/// `Variable`/`def_var`/`use_var` is Cranelift's mechanism for precisely
/// this shape: the SSA builder inserts the merge params itself, including
/// loop headers. Explicit `Instr::Phi`s are handled separately (edge
/// copies at predecessors — see `define_phi_edges` in driver.rs), so the
/// two mechanisms never double-handle a merge.
pub struct FuncLowerCtx<'a> {
    /// NIR FuncId -> already-imported `FuncRef` in the function under
    /// construction (covers self-recursion: every function imports every
    /// function, including itself).
    pub funcrefs: &'a HashMap<NirFuncId, FuncRef>,
    pub vars: HashMap<ValueId, Variable>,
    /// String-literal rodata: the `Const`'s dst ValueId -> (global value
    /// holding the byte address, byte length). Populated by the driver's
    /// data pass before lowering starts.
    pub strings: HashMap<ValueId, (GlobalValue, i64)>,
    pub value_types: HashMap<ValueId, Ty>,
    pub struct_fields: &'a HashMap<String, Vec<(String, Ty)>>,
    pub rt: RtRefs,
    pub pointer_type: ClifType,
    /// True when the enclosing NIR function returns `Unit` (its Cranelift
    /// signature therefore declares no return value — see
    /// `signature_for`). NIR still carries `Return { val: Some(unit) }`
    /// for such functions (the VM binds a real `VmValue::Unit`), so the
    /// Return arm must discard the value instead of returning it — without
    /// this flag the lowerer cannot tell "value to return" from "Unit
    /// dummy to drop", and emits `return v` against a `()` signature
    /// (verifier error).
    pub ret_is_unit: bool,
    /// True when lowering the `main` entry point. The native entry is
    /// `noctivue_main() -> i64`; an `Int` source result is returned and
    /// other source-level return types produce zero.
    pub is_entry: bool,
}

impl<'a> FuncLowerCtx<'a> {
    /// Read a NIR id through its `Variable`: resolves to the reaching
    /// definition on the current path (loop-carried values included —
    /// this is what a rebinding map cannot do).
    pub(crate) fn get(&self, builder: &mut FunctionBuilder, id: ValueId) -> ClifValue {
        let var = *self.vars.get(&id).unwrap_or_else(|| {
            panic!(
                "NIR ValueId {id} has no declared Cranelift variable — out-of-category \
                 type (aggregates/closures) reached representable-only lowering. This is \
                 a missing Step-2/3 category error surfacing as a backend panic instead \
                 of `UnsupportedInstr`: construction ops (which fail cleanly first) were \
                 bypassed, almost always via bare param-plumbing of an aggregate-typed \
                 value. Name the construct, don't just retry."
            )
        });
        builder.use_var(var)
    }

    /// Write a NIR id: `Move { dst: v0, src }` OVERWRITES slot v0 (see the
    /// struct doc comment) — never an alias, never a fresh binding.
    pub(crate) fn set(&mut self, builder: &mut FunctionBuilder, id: ValueId, val: ClifValue) {
        let var = *self.vars.get(&id).unwrap_or_else(|| {
            panic!(
                "NIR ValueId {id} has no declared Cranelift variable (see `get`'s \
                 message for what this means — same cause, write side)"
            )
        });
        builder.def_var(var, val);
    }
}

/// Emit `call fref(args)` and collect its results.
fn call(
    builder: &mut FunctionBuilder,
    fref: Option<FuncRef>,
    args: &[ClifValue],
) -> Vec<ClifValue> {
    let fref = fref.expect("runtime-dependent instruction passed freestanding validation");
    let inst = builder.ins().call(fref, args);
    builder.inst_results(inst).to_vec()
}

/// Emit `call fref(args)` requiring exactly one result.
fn call_one(builder: &mut FunctionBuilder, fref: Option<FuncRef>, args: &[ClifValue]) -> ClifValue {
    let results = call(builder, fref, args);
    *results.first().expect(
        "runtime helper declared with exactly one return in abi::RUNTIME_IMPORTS \
         must produce exactly one result — declaration/use drifted",
    )
}

fn native_field_layout(ty: &Ty, pointer_type: ClifType) -> Option<(u32, u32)> {
    match ty {
        Ty::Bool | Ty::Unit => Some((1, 1)),
        Ty::Int8 | Ty::UInt8 => Some((1, 1)),
        Ty::Int16 | Ty::UInt16 => Some((2, 2)),
        Ty::Int32 | Ty::UInt32 | Ty::Float32 => Some((4, 4)),
        Ty::Char => Some((4, 4)),
        Ty::Int | Ty::UInt | Ty::Float | Ty::String | Ty::List(_) | Ty::Tuple(_) => Some((8, 8)),
        Ty::Named(name, args)
            if (name == "Ptr" && args.len() == 1)
                || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
        {
            let size = pointer_type.bytes();
            Some((size, size))
        }
        Ty::Named(_, _) => Some((8, 8)),
        _ => None,
    }
}

fn align_to(value: u32, alignment: u32) -> u32 {
    (value + alignment - 1) & !(alignment - 1)
}

fn struct_field_offset(
    fields: &[(String, Ty)],
    wanted: &str,
    pointer_type: ClifType,
) -> Option<(u32, Ty, u32)> {
    let mut offset = 0;
    let mut max_align = 1;
    let mut result = None;
    for (name, ty) in fields {
        let (size, alignment) = native_field_layout(ty, pointer_type)?;
        offset = align_to(offset, alignment);
        if name == wanted {
            result = Some((offset, ty.clone()));
        }
        offset += size;
        max_align = max_align.max(alignment);
    }
    let total_size = align_to(offset.max(1), max_align);
    result.map(|(offset, ty)| (offset, ty, total_size))
}

fn store_as_i64(
    builder: &mut FunctionBuilder,
    value: ClifValue,
    ty: &Ty,
    pointer_type: ClifType,
) -> Option<ClifValue> {
    let bits = match clif_type_for_opt_with_pointer(ty, pointer_type)? {
        clif_types::I64 => value,
        clif_types::F64 => builder
            .ins()
            .bitcast(clif_types::I64, MemFlagsData::new(), value),
        clif_types::F32 => {
            let wide = builder.ins().fpromote(clif_types::F64, value);
            builder
                .ins()
                .bitcast(clif_types::I64, MemFlagsData::new(), wide)
        }
        clif_types::I8 => builder.ins().uextend(clif_types::I64, value),
        clif_types::I16 => builder.ins().uextend(clif_types::I64, value),
        clif_types::I32 => builder.ins().uextend(clif_types::I64, value),
        _ => return None,
    };
    Some(bits)
}

fn ordered_value_as_i64(
    builder: &mut FunctionBuilder,
    value: ClifValue,
    ty: &Ty,
    pointer_type: ClifType,
) -> Option<ClifValue> {
    let value_type = clif_type_for_opt_with_pointer(ty, pointer_type)?;
    if ty.is_signed_integer() && value_type != clif_types::I64 {
        return Some(builder.ins().sextend(clif_types::I64, value));
    }
    store_as_i64(builder, value, ty, pointer_type)
}

fn load_from_i64(
    builder: &mut FunctionBuilder,
    bits: ClifValue,
    ty: &Ty,
    pointer_type: ClifType,
) -> Option<ClifValue> {
    let value = match clif_type_for_opt_with_pointer(ty, pointer_type)? {
        clif_types::I64 => bits,
        clif_types::F64 => builder
            .ins()
            .bitcast(clif_types::F64, MemFlagsData::new(), bits),
        clif_types::F32 => {
            let wide = builder
                .ins()
                .bitcast(clif_types::F64, MemFlagsData::new(), bits);
            builder.ins().fdemote(clif_types::F32, wide)
        }
        clif_types::I8 => builder.ins().ireduce(clif_types::I8, bits),
        clif_types::I16 => builder.ins().ireduce(clif_types::I16, bits),
        clif_types::I32 => builder.ins().ireduce(clif_types::I32, bits),
        _ => return None,
    };
    Some(value)
}

fn checked_integer_binary(
    builder: &mut FunctionBuilder,
    function: Option<FuncRef>,
    ty: &Ty,
    lhs: ClifValue,
    rhs: ClifValue,
) -> ClifValue {
    let width = ty.integer_width().expect("checked integer operation type");
    let (lhs, rhs) = if width < 64 {
        if ty.is_signed_integer() {
            (
                builder.ins().sextend(clif_types::I64, lhs),
                builder.ins().sextend(clif_types::I64, rhs),
            )
        } else {
            (
                builder.ins().uextend(clif_types::I64, lhs),
                builder.ins().uextend(clif_types::I64, rhs),
            )
        }
    } else {
        (lhs, rhs)
    };
    let result = call_one(builder, function, &[lhs, rhs]);
    if width < 64 {
        builder.ins().ireduce(clif_type_for(ty), result)
    } else {
        result
    }
}

fn lower_return(builder: &mut FunctionBuilder, ctx: &FuncLowerCtx, val: Option<ValueId>) {
    if ctx.is_entry {
        let status =
            if let Some(value) = val.filter(|value| ctx.value_types.get(value) == Some(&Ty::Int)) {
                ctx.get(builder, value)
            } else {
                builder.ins().iconst(clif_types::I64, 0)
            };
        builder.ins().return_(&[status]);
    } else if ctx.ret_is_unit {
        if let Some(value) = val {
            ctx.get(builder, value);
        }
        builder.ins().return_(&[]);
    } else if let Some(value) = val {
        let return_value = ctx.get(builder, value);
        builder.ins().return_(&[return_value]);
    } else {
        builder.ins().return_(&[]);
    }
}

/// Lower one instruction from the straight-line category. Returns `false`
/// if `instr` is outside this category (the driver reports that as
/// `CompileError::UnsupportedInstr` naming the function and instruction).
pub fn lower_instr(builder: &mut FunctionBuilder, ctx: &mut FuncLowerCtx, instr: &Instr) -> bool {
    match instr {
        Instr::Const { dst, value, ty } => {
            let numeric_ty = match (value, &ty.inner) {
                (ConstValue::Int(_), ty) if ty.is_integer() => ty.clone(),
                (ConstValue::Float(_), ty) if ty.is_float() => ty.clone(),
                _ => match value {
                    ConstValue::Int(_) => Ty::Int,
                    ConstValue::Float(_) => Ty::Float,
                    _ => ty.inner.clone(),
                },
            };
            let v = match value {
                ConstValue::Int(i) => builder.ins().iconst(
                    clif_type_for_with_pointer(&numeric_ty, ctx.pointer_type),
                    *i as i64,
                ),
                ConstValue::Null => builder.ins().iconst(ctx.pointer_type, 0),
                ConstValue::Float(f) if matches!(numeric_ty, Ty::Float32) => {
                    builder.ins().f32const(*f as f32)
                }
                ConstValue::Float(f) => builder.ins().f64const(*f),
                ConstValue::Bool(b) => builder.ins().iconst(clif_types::I8, *b as i64),
                ConstValue::Unit => builder.ins().iconst(clif_types::I8, 0),
                ConstValue::String(_) => {
                    let (gv, len) = ctx.strings.get(dst).copied().unwrap_or_else(|| {
                        panic!(
                            "string literal {dst} has no precomputed rodata — the driver's \
                             data pass must register every ConstValue::String before lowering"
                        )
                    });
                    let ptr = builder.ins().symbol_value(clif_types::I64, gv);
                    let len_val = builder.ins().iconst(clif_types::I64, len);
                    call_one(builder, ctx.rt.str_from_parts, &[ptr, len_val])
                }
                ConstValue::Char(character) => builder
                    .ins()
                    .iconst(clif_types::I32, *character as u32 as i64),
            };
            ctx.set(builder, *dst, v);
        }
        Instr::FuncRef { dst, func, .. } => {
            let Some(fref) = ctx.funcrefs.get(func).copied() else {
                return false;
            };
            let value = builder.ins().func_addr(ctx.pointer_type, fref);
            ctx.set(builder, *dst, value);
        }
        Instr::ClosureEnvGet {
            dst,
            env,
            index,
            ty,
        } => {
            let base = ctx.get(builder, *env);
            let offset = builder
                .ins()
                .iadd_imm_u(base, (*index as i64) * 16 + 8);
            let raw = builder
                .ins()
                .load(clif_types::I64, MemFlagsData::new(), offset, 0);
            let value = match &ty.inner {
                Ty::Int | Ty::UInt | Ty::String | Ty::Pointer(_, _) | Ty::Reference(_, _) => raw,
                Ty::Int8 | Ty::UInt8 => builder.ins().ireduce(clif_types::I8, raw),
                Ty::Int16 | Ty::UInt16 => builder.ins().ireduce(clif_types::I16, raw),
                Ty::Int32 | Ty::UInt32 => builder.ins().ireduce(clif_types::I32, raw),
                Ty::Bool => builder.ins().ireduce(clif_types::I8, raw),
                Ty::Float | Ty::Float32 => raw,
                _ => raw,
            };
            ctx.set(builder, *dst, value);
        }
        Instr::ClosureNew {
            dst,
            func,
            captured,
            ty,
        } => {
            if !matches!(ty.inner, Ty::Fn(_, _)) {
                return false;
            }
            let Some(fref) = ctx.funcrefs.get(func).copied() else {
                return false;
            };
            let function_ptr = builder.ins().func_addr(ctx.pointer_type, fref);
            let function_raw = if ctx.pointer_type == clif_types::I64 {
                function_ptr
            } else {
                builder.ins().ireduce(clif_types::I64, function_ptr)
            };
            let env_bytes = builder
                .ins()
                .iconst(clif_types::I64, (captured.len() as i64) * 16);
            let env_ptr = call_one(builder, ctx.rt.alloc_bytes, &[env_bytes]);
            for (index, capture) in captured.iter().enumerate() {
                let value = ctx.get(builder, *capture);
                let capture_ty = ctx.value_types.get(capture).unwrap_or(&Ty::Unknown);
                let kind = super::abi::closure_capture_kind(capture_ty);
                let slot = builder.ins().iadd_imm_u(env_ptr, (index as i64) * 16);
                let kind_value = builder.ins().iconst(clif_types::I64, kind as i64);
                builder
                    .ins()
                    .store(MemFlagsData::new(), kind_value, slot, 0);
                let raw = match ctx.value_types.get(capture) {
                    Some(Ty::Int8) | Some(Ty::UInt8) | Some(Ty::Bool) => {
                        builder.ins().uextend(clif_types::I64, value)
                    }
                    Some(Ty::Int16) | Some(Ty::UInt16) => {
                        builder.ins().uextend(clif_types::I64, value)
                    }
                    Some(Ty::Int32) | Some(Ty::UInt32) => {
                        builder.ins().uextend(clif_types::I64, value)
                    }
                    _ => value,
                };
                let offset = builder.ins().iadd_imm_u(slot, 8);
                builder.ins().store(MemFlagsData::new(), raw, offset, 0);
            }
            let handle = call_one(
                builder,
                ctx.rt.closure_new,
                &[function_raw, env_ptr, env_bytes],
            );
            ctx.set(builder, *dst, handle);
        }

        // Slot overwrite, no instruction emitted: `Move { dst, src }`
        // redefines slot `dst` to `src`'s current value (see the struct
        // doc comment — `Assign` reuses the target's id, so this is the
        // instruction that makes `while` counters advance). Mechanically
        // identical to any other `set`, kept as its own arm so the
        // slot-semantics stays visible at the one site that matters.
        Instr::Move { dst, src } => {
            let s = ctx.get(builder, *src);
            ctx.set(builder, *dst, s);
        }

        Instr::StackAlloc { dst, ty } => {
            let Some(value_ty) = clif_type_for_opt_with_pointer(&ty.inner, ctx.pointer_type) else {
                return false;
            };
            let slot_size = value_ty.bytes().max(1);
            let slot = builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                slot_size,
                slot_size.trailing_zeros() as u8,
            ));
            let pointer = builder.ins().stack_addr(ctx.pointer_type, slot, 0);
            ctx.set(builder, *dst, pointer);
        }
        Instr::Load { dst, src, ty } => {
            let Some(value_ty) = clif_type_for_opt_with_pointer(&ty.inner, ctx.pointer_type) else {
                return false;
            };
            let pointer = ctx.get(builder, *src);
            let value = builder
                .ins()
                .load(value_ty, MemFlagsData::new(), pointer, 0);
            ctx.set(builder, *dst, value);
        }
        Instr::Store { val, ptr } => {
            let Some(value_ty) = ctx.value_types.get(val) else {
                return false;
            };
            if clif_type_for_opt_with_pointer(value_ty, ctx.pointer_type).is_none() {
                return false;
            }
            let value = ctx.get(builder, *val);
            let pointer = ctx.get(builder, *ptr);
            builder.ins().store(MemFlagsData::new(), value, pointer, 0);
        }

        Instr::RawAlloc { dst, bytes, .. } => {
            let size = ctx.get(builder, *bytes);
            let pointer = call_one(builder, ctx.rt.alloc_bytes, &[size]);
            ctx.set(builder, *dst, pointer);
        }
        Instr::RawRealloc {
            dst, ptr, bytes, ..
        } => {
            let pointer = ctx.get(builder, *ptr);
            let size = ctx.get(builder, *bytes);
            let resized = call_one(builder, ctx.rt.realloc_bytes, &[pointer, size]);
            ctx.set(builder, *dst, resized);
        }
        Instr::RawFree { ptr } => {
            let pointer = ctx.get(builder, *ptr);
            call(builder, ctx.rt.free_bytes, &[pointer]);
        }
        Instr::ByteBuffer { dst, op, args, .. } => {
            let zero = builder.ins().iconst(clif_types::I64, 0);
            let (handle, index, value) = match op {
                ByteBufferOp::New => (zero, ctx.get(builder, args[0]), zero),
                ByteBufferOp::Clone => (ctx.get(builder, args[0]), zero, zero),
                ByteBufferOp::Length
                | ByteBufferOp::Capacity
                | ByteBufferOp::Snapshot
                | ByteBufferOp::Release
                | ByteBufferOp::ViewLength
                | ByteBufferOp::ViewRelease => (ctx.get(builder, args[0]), zero, zero),
                ByteBufferOp::Append => {
                    (ctx.get(builder, args[0]), zero, ctx.get(builder, args[1]))
                }
                ByteBufferOp::Get => (ctx.get(builder, args[0]), ctx.get(builder, args[1]), zero),
                ByteBufferOp::ViewGet => {
                    (ctx.get(builder, args[0]), ctx.get(builder, args[1]), zero)
                }
                ByteBufferOp::Slice => (
                    ctx.get(builder, args[0]),
                    ctx.get(builder, args[1]),
                    ctx.get(builder, args[2]),
                ),
                ByteBufferOp::Align => (ctx.get(builder, args[0]), ctx.get(builder, args[1]), zero),
                ByteBufferOp::Write { scalar, .. } => {
                    let value = ctx.get(builder, args[1]);
                    let value = if scalar.width() == 8 {
                        value
                    } else if scalar.is_signed() {
                        builder.ins().sextend(clif_types::I64, value)
                    } else {
                        builder.ins().uextend(clif_types::I64, value)
                    };
                    (ctx.get(builder, args[0]), zero, value)
                }
                ByteBufferOp::Set | ByteBufferOp::Patch { .. } => (
                    ctx.get(builder, args[0]),
                    ctx.get(builder, args[1]),
                    if let ByteBufferOp::Patch { scalar, .. } = op {
                        let value = ctx.get(builder, args[2]);
                        if scalar.width() == 8 {
                            value
                        } else if scalar.is_signed() {
                            builder.ins().sextend(clif_types::I64, value)
                        } else {
                            builder.ins().uextend(clif_types::I64, value)
                        }
                    } else {
                        ctx.get(builder, args[2])
                    },
                ),
            };
            let op_code = op.runtime_code();
            let op_code = builder.ins().iconst(clif_types::I64, op_code as i64);
            let result = call_one(
                builder,
                ctx.rt.byte_buffer_op,
                &[op_code, handle, index, value],
            );
            ctx.set(builder, *dst, result);
        }
        Instr::OrderedCollection {
            dst,
            op,
            args,
            key_ty,
            value_ty,
            key_kind,
            compare_func,
            ty,
            ..
        } => {
            let zero = builder.ins().iconst(clif_types::I64, 0);
            let (handle, key, value, index) = match op {
                OrderedCollectionOp::MapNew | OrderedCollectionOp::SetNew => {
                    (zero, zero, zero, zero)
                }
                OrderedCollectionOp::MapLength
                | OrderedCollectionOp::SetLength
                | OrderedCollectionOp::MapRelease
                | OrderedCollectionOp::SetRelease => (ctx.get(builder, args[0]), zero, zero, zero),
                OrderedCollectionOp::MapInsert | OrderedCollectionOp::SetInsert => {
                    let Some(key_ty) = ctx.value_types.get(&args[1]) else {
                        return false;
                    };
                    let key_value = ctx.get(builder, args[1]);
                    let Some(key) =
                        ordered_value_as_i64(builder, key_value, key_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let value = if matches!(op, OrderedCollectionOp::MapInsert) {
                        let Some(value_ty) = ctx.value_types.get(&args[2]) else {
                            return false;
                        };
                        let source_value = ctx.get(builder, args[2]);
                        let Some(value) =
                            ordered_value_as_i64(builder, source_value, value_ty, ctx.pointer_type)
                        else {
                            return false;
                        };
                        value
                    } else {
                        zero
                    };
                    (ctx.get(builder, args[0]), key, value, zero)
                }
                OrderedCollectionOp::MapContains
                | OrderedCollectionOp::MapRemove
                | OrderedCollectionOp::SetContains
                | OrderedCollectionOp::SetRemove => {
                    let Some(key_ty) = ctx.value_types.get(&args[1]) else {
                        return false;
                    };
                    let key_value = ctx.get(builder, args[1]);
                    let Some(key) =
                        ordered_value_as_i64(builder, key_value, key_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    (ctx.get(builder, args[0]), key, zero, zero)
                }
                OrderedCollectionOp::MapGetOr => {
                    let Some(key_ty) = ctx.value_types.get(&args[1]) else {
                        return false;
                    };
                    let key_value = ctx.get(builder, args[1]);
                    let Some(key) =
                        ordered_value_as_i64(builder, key_value, key_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let Some(value_ty) = ctx.value_types.get(&args[2]) else {
                        return false;
                    };
                    let default_value = ctx.get(builder, args[2]);
                    let Some(default) =
                        ordered_value_as_i64(builder, default_value, value_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    (ctx.get(builder, args[0]), key, default, zero)
                }
                OrderedCollectionOp::MapKeyAt
                | OrderedCollectionOp::MapValueAt
                | OrderedCollectionOp::SetAt => (
                    ctx.get(builder, args[0]),
                    zero,
                    zero,
                    ctx.get(builder, args[1]),
                ),
            };
            let op_code = match op {
                OrderedCollectionOp::MapNew | OrderedCollectionOp::SetNew => 0,
                OrderedCollectionOp::MapLength | OrderedCollectionOp::SetLength => 1,
                OrderedCollectionOp::MapInsert | OrderedCollectionOp::SetInsert => 2,
                OrderedCollectionOp::MapContains | OrderedCollectionOp::SetContains => 3,
                OrderedCollectionOp::MapGetOr => 4,
                OrderedCollectionOp::MapRemove | OrderedCollectionOp::SetRemove => 5,
                OrderedCollectionOp::MapKeyAt | OrderedCollectionOp::SetAt => 6,
                OrderedCollectionOp::MapValueAt => 7,
                OrderedCollectionOp::MapRelease | OrderedCollectionOp::SetRelease => 8,
            };
            let op_code = builder.ins().iconst(clif_types::I64, op_code);
            let comparator = if let Some(func_id) = compare_func {
                let Some(function) = ctx.funcrefs.get(func_id).copied() else {
                    return false;
                };
                builder.ins().func_addr(ctx.pointer_type, function)
            } else {
                zero
            };
            let key_kind = builder.ins().iconst(clif_types::I64, *key_kind as i64);
            let result = call_one(
                builder,
                ctx.rt.ordered_map_op,
                &[op_code, handle, key, value, index, comparator, key_kind],
            );
            let result_ty = match op {
                OrderedCollectionOp::MapKeyAt | OrderedCollectionOp::SetAt => key_ty,
                OrderedCollectionOp::MapValueAt => {
                    let Some(value_ty) = value_ty.as_ref() else {
                        return false;
                    };
                    value_ty
                }
                _ => &ty.inner,
            };
            let Some(result) = load_from_i64(builder, result, result_ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, result);
        }

        Instr::HeapAlloc { dst, src, .. } => {
            let Some(source_ty) = ctx.value_types.get(src) else {
                return false;
            };
            let value = ctx.get(builder, *src);
            let Some(value) = store_as_i64(builder, value, source_ty, ctx.pointer_type) else {
                return false;
            };
            let handle = call_one(builder, ctx.rt.arc_alloc, &[value]);
            ctx.set(builder, *dst, handle);
        }
        Instr::ArcRetain { src } => {
            let handle = ctx.get(builder, *src);
            call(builder, ctx.rt.arc_retain, &[handle]);
        }
        Instr::ArcLoad { dst, src, .. } => {
            let handle = ctx.get(builder, *src);
            let bits = call_one(builder, ctx.rt.arc_load, &[handle]);
            let Some(ty) = ctx.value_types.get(dst) else {
                return false;
            };
            let Some(value) = load_from_i64(builder, bits, ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }
        Instr::ArcId { dst, src } => {
            let handle = ctx.get(builder, *src);
            ctx.set(builder, *dst, handle);
        }
        Instr::StaticLoad { dst, id, .. } => {
            let id = builder.ins().iconst(clif_types::I64, *id as i64);
            let bits = call_one(builder, ctx.rt.static_load, &[id]);
            let Some(ty) = ctx.value_types.get(dst) else {
                return false;
            };
            let Some(value) = load_from_i64(builder, bits, ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }
        Instr::StaticStore { id, src, ty } => {
            let id = builder.ins().iconst(clif_types::I64, *id as i64);
            let value = ctx.get(builder, *src);
            let Some(bits) = store_as_i64(builder, value, &ty.inner, ctx.pointer_type) else {
                return false;
            };
            call(builder, ctx.rt.static_store, &[id, bits]);
        }
        Instr::ArcRelease { src } => {
            let handle = ctx.get(builder, *src);
            call(builder, ctx.rt.arc_release, &[handle]);
        }
        Instr::WeakCreate { dst, src, .. } => {
            let handle = ctx.get(builder, *src);
            let weak = call_one(builder, ctx.rt.weak_create, &[handle]);
            ctx.set(builder, *dst, weak);
        }
        Instr::WeakLoad { dst, src, .. } => {
            let weak = ctx.get(builder, *src);
            let option = call_one(builder, ctx.rt.weak_load, &[weak]);
            ctx.set(builder, *dst, option);
        }
        Instr::UnownedCreate { dst, src, .. } => {
            let handle = ctx.get(builder, *src);
            let unowned = call_one(builder, ctx.rt.unowned_create, &[handle]);
            ctx.set(builder, *dst, unowned);
        }
        Instr::UnownedLoad { dst, src, .. } => {
            let unowned = ctx.get(builder, *src);
            let bits = call_one(builder, ctx.rt.unowned_load, &[unowned]);
            let Some(ty) = ctx.value_types.get(dst) else {
                return false;
            };
            let Some(value) = load_from_i64(builder, bits, ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }
        Instr::ClosureRetain { closure } => {
            let handle = ctx.get(builder, *closure);
            call(builder, ctx.rt.closure_retain, &[handle]);
        }
        Instr::WeakRetain { weak } => {
            let handle = ctx.get(builder, *weak);
            call(builder, ctx.rt.weak_retain, &[handle]);
        }
        Instr::UnownedRetain { unowned } => {
            let handle = ctx.get(builder, *unowned);
            call(builder, ctx.rt.unowned_retain, &[handle]);
        }
        Instr::WeakRelease { weak } => {
            let handle = ctx.get(builder, *weak);
            call(builder, ctx.rt.weak_release, &[handle]);
        }
        Instr::UnownedRelease { unowned } => {
            let handle = ctx.get(builder, *unowned);
            call(builder, ctx.rt.unowned_release, &[handle]);
        }

        Instr::LayoutOf { dst, ty, alignment } => {
            let Some((size, align)) = crate::nir::layout::type_layout(
                ty,
                ctx.struct_fields,
                u64::from(ctx.pointer_type.bytes()),
            ) else {
                return false;
            };
            let value = if *alignment { align } else { size };
            let value = builder.ins().iconst(clif_types::I64, value as i64);
            ctx.set(builder, *dst, value);
        }
        Instr::Add { dst, lhs, rhs, ty } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let v = match &ty.inner {
                Ty::String => call_one(builder, ctx.rt.str_concat, &[l, r]),
                numeric if numeric.is_float() => builder.ins().fadd(l, r),
                numeric if numeric.is_integer() => builder.ins().iadd(l, r),
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }
        Instr::Sub { dst, lhs, rhs, ty } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let v = match &ty.inner {
                numeric if numeric.is_float() => builder.ins().fsub(l, r),
                numeric if numeric.is_integer() => builder.ins().isub(l, r),
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }
        Instr::PointerOffset {
            dst,
            base,
            elements,
            subtract,
            pointer_ty,
        } => {
            let Some(element_ty) = pointer_ty.inner.pointee() else {
                return false;
            };
            let Some((element_size, _)) = crate::nir::layout::type_layout(
                element_ty,
                ctx.struct_fields,
                u64::from(ctx.pointer_type.bytes()),
            )
            .filter(|(size, _)| *size > 0 && *size <= i64::MAX as u64) else {
                return false;
            };
            let Some(index_ty) = ctx.value_types.get(elements) else {
                return false;
            };
            if !index_ty.is_integer() {
                return false;
            }
            let index = ctx.get(builder, *elements);
            let index_ty_clif = builder.func.dfg.value_type(index);
            let index = if index_ty_clif.bits() < 64 {
                if index_ty.is_signed_integer() {
                    builder.ins().sextend(clif_types::I64, index)
                } else {
                    builder.ins().uextend(clif_types::I64, index)
                }
            } else if index_ty_clif.bits() > 64 {
                builder.ins().ireduce(clif_types::I64, index)
            } else {
                index
            };
            let index = if *subtract {
                builder.ins().ineg(index)
            } else {
                index
            };
            let size = builder.ins().iconst(clif_types::I64, element_size as i64);
            let byte_offset = builder.ins().imul(index, size);
            let byte_offset = if ctx.pointer_type.bits() < 64 {
                builder.ins().ireduce(ctx.pointer_type, byte_offset)
            } else {
                byte_offset
            };
            let base = ctx.get(builder, *base);
            let result = builder.ins().iadd(base, byte_offset);
            ctx.set(builder, *dst, result);
        }
        Instr::PointerDifference {
            dst,
            lhs,
            rhs,
            pointer_ty,
        } => {
            let Some(element_ty) = pointer_ty.inner.pointee() else {
                return false;
            };
            let Some((element_size, _)) = crate::nir::layout::type_layout(
                element_ty,
                ctx.struct_fields,
                u64::from(ctx.pointer_type.bytes()),
            )
            .filter(|(size, _)| *size > 0 && *size <= i64::MAX as u64) else {
                return false;
            };
            let lhs = ctx.get(builder, *lhs);
            let rhs = ctx.get(builder, *rhs);
            let difference = builder.ins().isub(lhs, rhs);
            let difference = if ctx.pointer_type.bits() < 64 {
                builder.ins().sextend(clif_types::I64, difference)
            } else {
                difference
            };
            let size = builder.ins().iconst(clif_types::I64, element_size as i64);
            let elements = builder.ins().sdiv(difference, size);
            ctx.set(builder, *dst, elements);
        }
        Instr::Mul { dst, lhs, rhs, ty } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let v = match &ty.inner {
                numeric if numeric.is_float() => builder.ins().fmul(l, r),
                numeric if numeric.is_integer() => builder.ins().imul(l, r),
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }
        Instr::Div { dst, lhs, rhs, ty } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            // Integer division NEVER emits a bare sdiv/udiv: those trap the
            // process with no Noctivue-level diagnostic (the parity gap the
            // old NOTE comment on this arm warned about). The checked
            // helpers own the zero-check + message + exit code (see
            // runtime-native), so native div-by-zero is observable-identical
            // to the VM's DivisionByZero trap class.
            let v = match &ty.inner {
                numeric if numeric.is_float() => builder.ins().fdiv(l, r),
                numeric if numeric.is_signed_integer() => {
                    checked_integer_binary(builder, ctx.rt.checked_sdiv, &ty.inner, l, r)
                }
                numeric if numeric.is_unsigned_integer() => {
                    checked_integer_binary(builder, ctx.rt.checked_udiv, &ty.inner, l, r)
                }
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }
        Instr::Rem { dst, lhs, rhs, ty } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let v = match &ty.inner {
                // No `frem` in Cranelift IR — runtime helper, never traps
                // (matches the VM's float `%`, NaN/inf included).
                numeric if numeric.is_float() => {
                    if matches!(numeric, Ty::Float32) {
                        let l = builder.ins().fpromote(clif_types::F64, l);
                        let r = builder.ins().fpromote(clif_types::F64, r);
                        let result = call_one(builder, ctx.rt.frem, &[l, r]);
                        builder.ins().fdemote(clif_types::F32, result)
                    } else {
                        call_one(builder, ctx.rt.frem, &[l, r])
                    }
                }
                numeric if numeric.is_signed_integer() => {
                    checked_integer_binary(builder, ctx.rt.checked_srem, &ty.inner, l, r)
                }
                numeric if numeric.is_unsigned_integer() => {
                    checked_integer_binary(builder, ctx.rt.checked_urem, &ty.inner, l, r)
                }
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }
        Instr::Neg { dst, src, ty } => {
            let s = ctx.get(builder, *src);
            let v = if ty.inner.is_float() {
                builder.ins().fneg(s)
            } else {
                builder.ins().ineg(s)
            };
            ctx.set(builder, *dst, v);
        }
        Instr::Not { dst, src } => {
            let s = ctx.get(builder, *src);
            // Bool-not: bitwise_not then mask to 0/1. (Int-not per the VM's
            // `not_value`, which also accepts Int, would need a separate
            // path — Step 1's fixtures are Bool-only for `!`; extend when
            // an Int-`!` fixture actually exists.)
            let v = builder.ins().bxor_imm_u(s, 1);
            ctx.set(builder, *dst, v);
        }
        Instr::BitNot { dst, src, .. } => {
            let source = ctx.get(builder, *src);
            let value = builder.ins().bnot(source);
            ctx.set(builder, *dst, value);
        }
        Instr::Bitwise {
            dst,
            op,
            lhs,
            rhs,
            ty,
        } => {
            let (left, right) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let value = match op {
                BitwiseOp::And => builder.ins().band(left, right),
                BitwiseOp::Or => builder.ins().bor(left, right),
                BitwiseOp::Xor => builder.ins().bxor(left, right),
                BitwiseOp::Shl | BitwiseOp::Shr => {
                    let width = ty.inner.integer_width().unwrap_or(64);
                    let mask = builder
                        .ins()
                        .iconst(clif_type_for(&ty.inner), (width - 1) as i64);
                    let shift = builder.ins().band(right, mask);
                    match op {
                        BitwiseOp::Shl => builder.ins().ishl(left, shift),
                        BitwiseOp::Shr if ty.inner.is_signed_integer() => {
                            builder.ins().sshr(left, shift)
                        }
                        BitwiseOp::Shr => builder.ins().ushr(left, shift),
                        _ => return false,
                    }
                }
            };
            ctx.set(builder, *dst, value);
        }
        Instr::Cast {
            dst,
            src,
            from_ty,
            to_ty,
        } => {
            let source = ctx.get(builder, *src);
            let Some(value) = cast_value(
                builder,
                source,
                &from_ty.inner,
                &to_ty.inner,
                ctx.pointer_type,
            ) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }
        Instr::TimeUnixMs { .. } => return false,
        Instr::ICmp { dst, op, lhs, rhs } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            let lhs_ty = ctx.value_types.get(lhs);
            let is_unsigned = lhs_ty.is_some_and(Ty::is_unsigned_integer);
            use cranelift_codegen::ir::condcodes::IntCC;
            let cc = match op {
                CmpOp::Eq => IntCC::Equal,
                CmpOp::Ne => IntCC::NotEqual,
                CmpOp::Lt if is_unsigned => IntCC::UnsignedLessThan,
                CmpOp::Le if is_unsigned => IntCC::UnsignedLessThanOrEqual,
                CmpOp::Gt if is_unsigned => IntCC::UnsignedGreaterThan,
                CmpOp::Ge if is_unsigned => IntCC::UnsignedGreaterThanOrEqual,
                CmpOp::Lt => IntCC::SignedLessThan,
                CmpOp::Le => IntCC::SignedLessThanOrEqual,
                CmpOp::Gt => IntCC::SignedGreaterThan,
                CmpOp::Ge => IntCC::SignedGreaterThanOrEqual,
            };
            let v = builder.ins().icmp(cc, l, r);
            ctx.set(builder, *dst, v);
        }
        Instr::FCmp { dst, op, lhs, rhs } => {
            let (l, r) = (ctx.get(builder, *lhs), ctx.get(builder, *rhs));
            use cranelift_codegen::ir::condcodes::FloatCC;
            let cc = match op {
                CmpOp::Eq => FloatCC::Equal,
                CmpOp::Ne => FloatCC::NotEqual,
                CmpOp::Lt => FloatCC::LessThan,
                CmpOp::Le => FloatCC::LessThanOrEqual,
                CmpOp::Gt => FloatCC::GreaterThan,
                CmpOp::Ge => FloatCC::GreaterThanOrEqual,
            };
            let v = builder.ins().fcmp(cc, l, r);
            ctx.set(builder, *dst, v);
        }

        Instr::ToString { dst, src, from_ty } => {
            let s = ctx.get(builder, *src);
            let from_ty = if matches!(from_ty, Ty::Unknown) {
                let Some(inferred) = ctx.value_types.get(src) else {
                    return false;
                };
                inferred
            } else {
                from_ty
            };
            // Type-directed: each source type converts differently, and
            // the NIR records the type at lowering time (when it is known)
            // precisely so this backend doesn't have to rediscover it.
            let v = match from_ty {
                numeric if numeric.is_integer() => {
                    let width = numeric.integer_width().unwrap_or(64);
                    let s = if width < 64 {
                        if numeric.is_signed_integer() {
                            builder.ins().sextend(clif_types::I64, s)
                        } else {
                            builder.ins().uextend(clif_types::I64, s)
                        }
                    } else {
                        s
                    };
                    call_one(builder, ctx.rt.str_from_int, &[s])
                }
                numeric if numeric.is_float() => {
                    let s = if matches!(numeric, Ty::Float32) {
                        builder.ins().fpromote(clif_types::F64, s)
                    } else {
                        s
                    };
                    call_one(builder, ctx.rt.str_from_float, &[s])
                }
                Ty::Bool => call_one(builder, ctx.rt.str_from_bool, &[s]),
                Ty::Char => call_one(builder, ctx.rt.str_from_char, &[s]),
                // String-to-String is the identity (interpolation of an
                // already-string part emits ToString per lowering.rs).
                Ty::String => s,
                // Unit/aggregates do not have string conversions.
                _ => return false,
            };
            ctx.set(builder, *dst, v);
        }

        Instr::Call {
            dst,
            func,
            args,
            ret_ty,
        } => {
            let Some(fref) = ctx.funcrefs.get(func).copied() else {
                return false;
            };
            let arg_vals: Vec<ClifValue> = args.iter().map(|a| ctx.get(builder, *a)).collect();
            let results = call(builder, Some(fref), &arg_vals);
            // Unit-returning callees declare no Cranelift return (see
            // `signature_for`), so there is no SSA value to bind — dst gets
            // the same dummy Unit representation `Const Unit` uses. The VM
            // binds a real `VmValue::Unit` here; both are defined values
            // that carry no information, never meaningfully read.
            let v = if matches!(ret_ty.inner, Ty::Unit) {
                builder.ins().iconst(clif_types::I8, 0)
            } else {
                *results.first().expect(
                    "non-Unit call produced no result — signature_for declares one \
                     return for every non-Unit type; declaration/use drifted",
                )
            };
            ctx.set(builder, *dst, v);
        }
        Instr::CallIndirect {
            dst,
            func_ptr,
            args,
            ret_ty,
        } => {
            let Some(func_ty) = ctx.value_types.get(func_ptr) else {
                return false;
            };
            let (params, result) = match func_ty {
                Ty::Fn(params, result) => (params, result.as_ref()),
                Ty::Named(name, c_fn_args) if name == "CFunction" => {
                    let [Ty::Fn(params, result)] = c_fn_args.as_slice() else {
                        return false;
                    };
                    (params, result.as_ref())
                }
                _ => return false,
            };
            if params.len() != args.len() || result != &ret_ty.inner {
                return false;
            }
            let mut signature = Signature::new(builder.func.signature.call_conv);
            for param_ty in params {
                let Some(param) = clif_type_for_opt_with_pointer(param_ty, ctx.pointer_type) else {
                    return false;
                };
                signature.params.push(AbiParam::new(param));
            }
            if !matches!(result, Ty::Unit) {
                let Some(result_ty) = clif_type_for_opt_with_pointer(result, ctx.pointer_type)
                else {
                    return false;
                };
                signature.returns.push(AbiParam::new(result_ty));
            }
            let signature = builder.import_signature(signature);
            let callee = ctx.get(builder, *func_ptr);
            let arg_vals: Vec<_> = args.iter().map(|arg| ctx.get(builder, *arg)).collect();
            let call = builder.ins().call_indirect(signature, callee, &arg_vals);
            let results = builder.inst_results(call);
            let value = if matches!(result, Ty::Unit) {
                builder.ins().iconst(clif_types::I8, 0)
            } else {
                let Some(value) = results.first().copied() else {
                    return false;
                };
                value
            };
            ctx.set(builder, *dst, value);
        }

        Instr::StructNew {
            dst,
            fields,
            field_names,
            ty,
        } => match &ty.inner {
            Ty::Named(name, _) => {
                let Some(layout) = ctx.struct_fields.get(name) else {
                    return false;
                };
                if fields.len() != field_names.len() || fields.len() != layout.len() {
                    return false;
                }
                let Some((_, _, size)) = layout
                    .last()
                    .and_then(|(field, _)| struct_field_offset(layout, field, ctx.pointer_type))
                else {
                    return false;
                };
                let size_val = builder.ins().iconst(clif_types::I64, size as i64);
                let ptr = call_one(builder, ctx.rt.alloc, &[size_val]);
                for (value, field_name) in fields.iter().zip(field_names) {
                    let Some((offset, field_ty, _)) =
                        struct_field_offset(layout, field_name, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let Some(_) = clif_type_for_opt_with_pointer(&field_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let value = ctx.get(builder, *value);
                    builder
                        .ins()
                        .store(MemFlagsData::new(), value, ptr, offset as i32);
                }
                ctx.set(builder, *dst, ptr);
            }
            Ty::List(element_ty) => {
                if !field_names.is_empty()
                    || fields
                        .iter()
                        .any(|id| ctx.value_types.get(id) != Some(element_ty.as_ref()))
                {
                    return false;
                }
                let size = ((fields.len() + 1) * 8) as i64;
                let size_val = builder.ins().iconst(clif_types::I64, size);
                let ptr = call_one(builder, ctx.rt.alloc, &[size_val]);
                let len = builder.ins().iconst(clif_types::I64, fields.len() as i64);
                builder.ins().store(MemFlagsData::new(), len, ptr, 0);
                for (index, value) in fields.iter().enumerate() {
                    let value = ctx.get(builder, *value);
                    let Some(bits) = store_as_i64(builder, value, element_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    builder
                        .ins()
                        .store(MemFlagsData::new(), bits, ptr, ((index + 1) * 8) as i32);
                }
                ctx.set(builder, *dst, ptr);
            }
            Ty::Tuple(element_tys) => {
                if !field_names.is_empty() || fields.len() != element_tys.len() {
                    return false;
                }
                let size = ((fields.len() + 1) * 8) as i64;
                let size_val = builder.ins().iconst(clif_types::I64, size);
                let ptr = call_one(builder, ctx.rt.alloc, &[size_val]);
                let len = builder.ins().iconst(clif_types::I64, fields.len() as i64);
                builder.ins().store(MemFlagsData::new(), len, ptr, 0);
                for (index, (value, element_ty)) in fields.iter().zip(element_tys).enumerate() {
                    let value = ctx.get(builder, *value);
                    let Some(bits) = store_as_i64(builder, value, element_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    builder
                        .ins()
                        .store(MemFlagsData::new(), bits, ptr, ((index + 1) * 8) as i32);
                }
                ctx.set(builder, *dst, ptr);
            }
            _ => return false,
        },

        Instr::FieldGet {
            dst,
            obj,
            field,
            ty,
        } => {
            let Some(object_ty) = ctx.value_types.get(obj).cloned() else {
                return false;
            };
            let mut ptr = ctx.get(builder, *obj);
            let object_ty = match &object_ty {
                Ty::Reference(inner, _) => {
                    let Some(reference_ty) =
                        clif_type_for_opt_with_pointer(inner, ctx.pointer_type)
                    else {
                        return false;
                    };
                    ptr = builder
                        .ins()
                        .load(reference_ty, MemFlagsData::new(), ptr, 0);
                    inner.as_ref()
                }
                Ty::Pointer(inner, _) => inner.as_ref(),
                other => other,
            };
            match object_ty {
                Ty::Named(name, _) => {
                    let Some(layout) = ctx.struct_fields.get(name) else {
                        return false;
                    };
                    let Some((offset, field_ty, _)) =
                        struct_field_offset(layout, field, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let Some(clif_ty) = clif_type_for_opt_with_pointer(&field_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    let value =
                        builder
                            .ins()
                            .load(clif_ty, MemFlagsData::new(), ptr, offset as i32);
                    ctx.set(builder, *dst, value);
                }
                Ty::Tuple(element_tys) => {
                    let Some(index) = field
                        .parse::<usize>()
                        .ok()
                        .filter(|i| *i < element_tys.len())
                    else {
                        return false;
                    };
                    let bits = builder.ins().load(
                        clif_types::I64,
                        MemFlagsData::new(),
                        ptr,
                        ((index + 1) * 8) as i32,
                    );
                    let Some(value) = load_from_i64(builder, bits, &ty.inner, ctx.pointer_type)
                    else {
                        return false;
                    };
                    ctx.set(builder, *dst, value);
                }
                _ => return false,
            }
        }

        Instr::FieldSet {
            dst,
            obj,
            field,
            val,
        } => {
            let Some(Ty::Named(name, _)) = ctx.value_types.get(obj) else {
                return false;
            };
            let Some(layout) = ctx.struct_fields.get(name) else {
                return false;
            };
            let Some((_, _, size)) = layout
                .last()
                .and_then(|(f, _)| struct_field_offset(layout, f, ctx.pointer_type))
            else {
                return false;
            };
            if !layout.iter().any(|(f, _)| f == field) {
                return false;
            }
            let ptr = ctx.get(builder, *obj);
            let size_val = builder.ins().iconst(clif_types::I64, size as i64);
            let new_ptr = call_one(builder, ctx.rt.alloc, &[size_val]);
            for (name, field_ty) in layout {
                let Some((offset, _, _)) = struct_field_offset(layout, name, ctx.pointer_type)
                else {
                    return false;
                };
                let value = if name == field {
                    ctx.get(builder, *val)
                } else {
                    let Some(clif_ty) = clif_type_for_opt_with_pointer(field_ty, ctx.pointer_type)
                    else {
                        return false;
                    };
                    builder
                        .ins()
                        .load(clif_ty, MemFlagsData::new(), ptr, offset as i32)
                };
                builder
                    .ins()
                    .store(MemFlagsData::new(), value, new_ptr, offset as i32);
            }
            ctx.set(builder, *dst, new_ptr);
        }

        Instr::ListLen { dst, src } => {
            let Some(source_ty) = ctx.value_types.get(src) else {
                return false;
            };
            let ptr = ctx.get(builder, *src);
            let len = match source_ty {
                Ty::List(_) => builder
                    .ins()
                    .load(clif_types::I64, MemFlagsData::new(), ptr, 0),
                Ty::String => builder
                    .ins()
                    .load(clif_types::I64, MemFlagsData::new(), ptr, 8),
                Ty::Tuple(items) => builder.ins().iconst(clif_types::I64, items.len() as i64),
                _ => return false,
            };
            ctx.set(builder, *dst, len);
        }

        Instr::ListIndex {
            dst,
            src,
            index,
            ty,
        } => {
            let Some(source_ty) = ctx.value_types.get(src) else {
                return false;
            };
            let list = ctx.get(builder, *src);
            let index = ctx.get(builder, *index);
            let value = match source_ty {
                Ty::List(_) | Ty::Tuple(_) => {
                    let bits = call(builder, ctx.rt.list_get, &[list, index])[0];
                    let Some(value) = load_from_i64(builder, bits, &ty.inner, ctx.pointer_type)
                    else {
                        return false;
                    };
                    value
                }
                Ty::String if matches!(ty.inner, Ty::Char) => {
                    call(builder, ctx.rt.string_char_at, &[list, index])[0]
                }
                _ => return false,
            };
            ctx.set(builder, *dst, value);
        }
        Instr::ListAppend {
            dst,
            src,
            value,
            element_ty,
        } => {
            let Some(Ty::List(list_element_ty)) = ctx.value_types.get(src) else {
                return false;
            };
            if !matches!(list_element_ty.as_ref(), Ty::Unknown)
                && list_element_ty.as_ref() != &element_ty.inner
            {
                return false;
            }
            let list = ctx.get(builder, *src);
            let value = ctx.get(builder, *value);
            let Some(packed_value) =
                store_as_i64(builder, value, &element_ty.inner, ctx.pointer_type)
            else {
                return false;
            };
            let appended = call(builder, ctx.rt.list_append, &[list, packed_value])[0];
            ctx.set(builder, *dst, appended);
        }

        Instr::EnumTag { dst, src } => {
            let ptr = ctx.get(builder, *src);
            let tag = builder
                .ins()
                .load(clif_types::I64, MemFlagsData::new(), ptr, 0);
            ctx.set(builder, *dst, tag);
        }

        Instr::EnumPayload {
            dst,
            src,
            index,
            ty,
        } => {
            let payload_ty = if !matches!(ty.inner, Ty::Unknown) {
                ty.inner.clone()
            } else {
                match ctx.value_types.get(src) {
                    Some(Ty::Option(inner)) => inner.as_ref().clone(),
                    Some(Ty::Result(ok, err)) if ok == err => ok.as_ref().clone(),
                    _ => return false,
                }
            };
            let ptr = ctx.get(builder, *src);
            let bits = builder.ins().load(
                clif_types::I64,
                MemFlagsData::new(),
                ptr,
                (8 + 8 * *index) as i32,
            );
            let Some(value) = load_from_i64(builder, bits, &payload_ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }

        Instr::EnumNew {
            dst, tag, fields, ..
        } => {
            let size = (8 + 8 * fields.len()) as i64;
            let size_val = builder.ins().iconst(clif_types::I64, size);
            let ptr = call_one(builder, ctx.rt.alloc, &[size_val]);
            let tag = ctx.get(builder, *tag);
            builder.ins().store(MemFlagsData::new(), tag, ptr, 0);
            for (index, value) in fields.iter().enumerate() {
                let Some(value_ty) = ctx.value_types.get(value) else {
                    return false;
                };
                let value = ctx.get(builder, *value);
                let Some(bits) = store_as_i64(builder, value, value_ty, ctx.pointer_type) else {
                    return false;
                };
                builder
                    .ins()
                    .store(MemFlagsData::new(), bits, ptr, (8 + 8 * index) as i32);
            }
            ctx.set(builder, *dst, ptr);
        }

        Instr::OptionNone { dst, .. } => {
            let size = builder.ins().iconst(clif_types::I64, 16);
            let ptr = call_one(builder, ctx.rt.alloc, &[size]);
            ctx.set(builder, *dst, ptr);
        }

        Instr::OptionSome { dst, val, .. }
        | Instr::ResultOk { dst, val, .. }
        | Instr::ResultErr { dst, val, .. } => {
            let Some(value_ty) = ctx.value_types.get(val) else {
                return false;
            };
            let value = ctx.get(builder, *val);
            let Some(bits) = store_as_i64(builder, value, value_ty, ctx.pointer_type) else {
                return false;
            };
            let size = builder.ins().iconst(clif_types::I64, 16);
            let ptr = call_one(builder, ctx.rt.alloc, &[size]);
            let tag = if matches!(instr, Instr::OptionSome { .. } | Instr::ResultErr { .. }) {
                1
            } else {
                0
            };
            let tag = builder.ins().iconst(clif_types::I64, tag);
            builder.ins().store(MemFlagsData::new(), tag, ptr, 0);
            builder.ins().store(MemFlagsData::new(), bits, ptr, 8);
            ctx.set(builder, *dst, ptr);
        }

        Instr::TryUnwrap { dst, src, ty } => {
            let Some(source_ty) = ctx.value_types.get(src) else {
                return false;
            };
            let payload_ty = if matches!(ty.inner, Ty::Unknown) {
                let Some(inferred) = ctx.value_types.get(dst) else {
                    return false;
                };
                inferred
            } else {
                &ty.inner
            };
            let ptr = ctx.get(builder, *src);
            let tag = builder
                .ins()
                .load(clif_types::I64, MemFlagsData::new(), ptr, 0);
            let expected = match source_ty {
                Ty::Option(_) => 1,
                Ty::Result(_, _) => 0,
                _ => return false,
            };
            let invalid = builder.ins().icmp_imm_s(
                cranelift_codegen::ir::condcodes::IntCC::NotEqual,
                tag,
                expected,
            );
            builder
                .ins()
                .trapnz(invalid, cranelift_codegen::ir::TrapCode::unwrap_user(1));
            let bits = builder
                .ins()
                .load(clif_types::I64, MemFlagsData::new(), ptr, 8);
            let Some(value) = load_from_i64(builder, bits, payload_ty, ctx.pointer_type) else {
                return false;
            };
            ctx.set(builder, *dst, value);
        }

        Instr::Print { val, newline } => {
            // One header-pointer argument (abi.rs string model). No dst:
            // Print is a statement-shaped instruction in a value world.
            let s = ctx.get(builder, *val);
            // `println` was previously lowered as `print` here, dropping
            // the trailing newline on native builds. The runtime already
            // exports `noctivue_rt_io_writeln` for exactly this shape
            // ("stdout plus a newline, matches the interpreter's
            // `println!`"), so the fix needs no new ABI entry.
            if *newline {
                call(builder, ctx.rt.io_writeln, &[s]);
            } else {
                call(builder, ctx.rt.print, &[s]);
            }
        }

        // Phase 5/M4 host-IO scalar subset: each builtin is one runtime
        // call with header-pointer (String), I64 (Int), or I8 (Bool)
        // operands — the same one-call shape as `Print` above.
        // Negative sleep is trapped inside the runtime (which owns the
        // message, like `checked_sdiv` owns division-by-zero), so no
        // extra codegen here either.
        Instr::Sleep { ms } => {
            let m = ctx.get(builder, *ms);
            call(builder, ctx.rt.sleep_ms, &[m]);
        }
        Instr::ProcessExit { code } => {
            let code = ctx.get(builder, *code);
            call(builder, ctx.rt.exit, &[code]);
        }
        Instr::ProcessArgs { dst } => {
            let args = call_one(builder, ctx.rt.args, &[]);
            ctx.set(builder, *dst, args);
        }
        Instr::FsExists { dst, path } => {
            let p = ctx.get(builder, *path);
            let v = call_one(builder, ctx.rt.fs_exists, &[p]);
            ctx.set(builder, *dst, v);
        }
        Instr::FsReadBytes { dst, path } => {
            let p = ctx.get(builder, *path);
            let result = call_one(builder, ctx.rt.fs_read_bytes, &[p]);
            ctx.set(builder, *dst, result);
        }
        Instr::FsWriteBytes { dst, path, bytes } => {
            let p = ctx.get(builder, *path);
            let list = ctx.get(builder, *bytes);
            let result = call_one(builder, ctx.rt.fs_write_bytes, &[p, list]);
            ctx.set(builder, *dst, result);
        }
        Instr::IoWrite { src } => {
            let s = ctx.get(builder, *src);
            call(builder, ctx.rt.io_write, &[s]);
        }
        Instr::IoWriteLn { src } => {
            let s = ctx.get(builder, *src);
            call(builder, ctx.rt.io_writeln, &[s]);
        }
        Instr::EnvSet { name, value } => {
            let n = ctx.get(builder, *name);
            let v = ctx.get(builder, *value);
            call(builder, ctx.rt.env_set, &[n, v]);
        }
        Instr::LogEmit { level, message } => {
            let l = ctx.get(builder, *level);
            let m = ctx.get(builder, *message);
            call(builder, ctx.rt.log_emit, &[l, m]);
        }
        Instr::HttpServerRegister {
            server,
            method,
            path,
            handler,
        } => {
            let s = ctx.get(builder, *server);
            let m = ctx.get(builder, *method);
            let p = ctx.get(builder, *path);
            let h = ctx.get(builder, *handler);
            call(builder, ctx.rt.http_server_register, &[s, m, p, h]);
        }
        Instr::HttpServerShutdown { server } => {
            let s = ctx.get(builder, *server);
            call(builder, ctx.rt.http_server_shutdown, &[s]);
        }
        Instr::ClosureCall {
            dst,
            closure,
            args,
            ret_ty,
        } => {
            let handle = ctx.get(builder, *closure);
            let function_ptr = call_one(builder, ctx.rt.closure_func, &[handle]);
            let env_ptr = call_one(builder, ctx.rt.closure_env, &[handle]);
            let mut signature = Signature::new(builder.func.signature.call_conv);
            signature.params.push(AbiParam::new(clif_types::I64));
            for arg in args {
                let Some(arg_ty) = ctx.value_types.get(arg) else {
                    return false;
                };
                let Some(clif_ty) = clif_type_for_opt_with_pointer(arg_ty, ctx.pointer_type) else {
                    return false;
                };
                signature.params.push(AbiParam::new(clif_ty));
            }
            if !matches!(ret_ty.inner, Ty::Unit) {
                let Some(return_ty) =
                    clif_type_for_opt_with_pointer(&ret_ty.inner, ctx.pointer_type)
                else {
                    return false;
                };
                signature.returns.push(AbiParam::new(return_ty));
            }
            let signature = builder.import_signature(signature);
            let mut call_args = vec![env_ptr];
            call_args.extend(args.iter().map(|arg| ctx.get(builder, *arg)));
            let call = builder
                .ins()
                .call_indirect(signature, function_ptr, &call_args);
            let results = builder.inst_results(call);
            let value = if matches!(ret_ty.inner, Ty::Unit) {
                builder.ins().iconst(clif_types::I8, 0)
            } else {
                results
                    .first()
                    .copied()
                    .unwrap_or_else(|| builder.ins().iconst(clif_types::I64, 0))
            };
            ctx.set(builder, *dst, value);
        }
        Instr::ClosureRelease { closure } => {
            let handle = ctx.get(builder, *closure);
            call(builder, ctx.rt.closure_release, &[handle]);
        }

        Instr::Return { val } => lower_return(builder, ctx, *val),
        Instr::EarlyReturn { val } => lower_return(builder, ctx, Some(*val)),

        // Everything else belongs to a later step — including the
        // VM-only host-IO builtins and remaining managed-mode operations:
        // the driver's `is_supported` pre-check rejects them with a
        // clean `UnsupportedInstr` naming the instruction, never a
        // silently-skipped call.
        Instr::HttpSend { .. }
        | Instr::HttpServerListen { .. }
        | Instr::HttpServerServeLoop { .. }
        | Instr::DbOpen { .. }
        | Instr::DbExec { .. }
        | Instr::DbQuery { .. }
        | Instr::DbClose { .. }
        | Instr::TimeMonoMs { .. }
        | Instr::RngSeed { .. }
        | Instr::RngNext { .. }
        | Instr::TaskCancel { .. }
        | Instr::FsRead { .. }
        | Instr::FsWrite { .. }
        | Instr::FsListDir { .. }
        | Instr::FsModifiedMillis { .. }
        | Instr::EnvGet { .. }
        | Instr::ConfigGet { .. }
        | Instr::DotenvLoad { .. }
        | Instr::Branch { .. }
        | Instr::CondBranch { .. }
        | Instr::Switch { .. }
        | Instr::Phi { .. }
        | Instr::Unreachable => {
            return false; // not this category - caller dispatches to Step 2/3/4
        }
    }
    true
}

/// Build a Cranelift `Signature` from a NIR `FuncSig`, for the
/// straight-line subset (scalar + String params/return only — Step 2
/// extends this once aggregates can appear in signatures). `Unit`
/// returns declare no result; callers and callees agree by construction
/// because both go through this function.
pub fn signature_for(
    sig: &crate::nir::types::FuncSig,
    call_conv: CallConv,
    pointer_type: ClifType,
) -> Result<Signature, String> {
    let mut s = Signature::new(call_conv);
    for p in &sig.params {
        let ty = clif_type_for_opt_with_pointer(&p.inner, pointer_type)
            .ok_or_else(|| format!("unsupported parameter type `{}`", p.inner))?;
        s.params.push(AbiParam::new(ty));
    }
    if !matches!(sig.ret.inner, Ty::Unit) {
        let ty = clif_type_for_opt_with_pointer(&sig.ret.inner, pointer_type)
            .ok_or_else(|| format!("unsupported return type `{}`", sig.ret.inner))?;
        s.returns.push(AbiParam::new(ty));
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nir::types::{FuncSig, Mode, NirTy};

    #[test]
    fn c_abi_pointer_signature_uses_target_pointer_type() {
        let pointer = Ty::Named("Ptr".to_string(), vec![Ty::Char]);
        let signature = signature_for(
            &FuncSig::new(
                vec![NirTy::native(pointer.clone())],
                NirTy::native(pointer),
                Mode::Native,
            ),
            CallConv::Fast,
            clif_types::I32,
        )
        .expect("pointer types are supported");
        assert_eq!(signature.params[0].value_type, clif_types::I32);
        assert_eq!(signature.returns[0].value_type, clif_types::I32);
    }

    #[test]
    fn unresolved_signature_types_return_an_error_instead_of_panicking() {
        let error = signature_for(
            &FuncSig::new(
                vec![NirTy::native(Ty::Unknown)],
                NirTy::native(Ty::Unit),
                Mode::Native,
            ),
            CallConv::Fast,
            clif_types::I64,
        )
        .expect_err("an unresolved parameter type cannot be lowered");
        assert!(error.contains("unsupported parameter type"));
    }
}
