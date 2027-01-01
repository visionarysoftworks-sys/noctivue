//! Whole-module Cranelift compilation driver (Phase 3, Step 1c).
//!
//! Owns the `ObjectModule` for the compile unit's lifetime, declares every
//! NIR function's signature up front (so forward calls resolve regardless
//! of declaration order — NIR.md's `FuncId` table already guarantees
//! stable ids independent of source order), then lowers each function body
//! via `lower::lower_instr`, and finally emits a linkable object file.
//!
//! Scope, matching Step 1's category: straight-line
//! arithmetic/const/call/return/print/tostring only. A function containing
//! any Step-2+ instruction (control flow beyond a single-block Return,
//! aggregates, closures, managed-mode ops) hits `lower_instr`'s `return
//! false` path for that instruction and this driver treats that as a hard
//! compile error naming the function and instruction — never a
//! silently-skipped instruction, per NIR.md §4's "no silent recovery"
//! discipline that the rest of this codebase follows.
//!
//! Ordering inside `compile_function` matters: everything that needs
//! `&mut Function` for *declaration* (callee `FuncRef`s, runtime
//! `FuncRef`s, string-literal `GlobalValue`s) is resolved BEFORE the
//! `FunctionBuilder` is created, because the builder owns `&mut Function`
//! from then on. The lowerer itself only ever reads precomputed refs.
//!
//! ## Entry convention
//!
//! The source-level `main` becomes the exported symbol `noctivue_main`
//! with signature `() -> i64`: an `Int` result is the process exit code,
//! while other source-level return types map to zero. The generated Rust
//! shim enforces the supported 0–255 range. A `main` WITH parameters is
//! rejected (native argv support is provided separately); a module
//! WITHOUT `main` is rejected at compile time.

use std::collections::HashMap;
use std::path::Path;

use cranelift_codegen::ir::{
    condcodes::IntCC, types as clif_types, AbiParam, Block as ClifBlock, FuncRef, GlobalValue,
    InstBuilder, MemFlagsData, Signature, UserFuncName,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId as ClifFuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::backends::{
    ArtifactFormat, BackendArtifact, BackendError, BackendOptions, CodegenBackend,
    OptimizationLevel, TargetSpec,
};
use crate::diagnostics::Span;
use crate::hir::types::Ty;
use crate::nir::instr::{ConstValue, Instr};
use crate::nir::module::NirModule;
use crate::nir::types::{BlockId as NirBlockId, FuncId as NirFuncId, ValueId};

use super::abi::{
    NOCTIVUE_DASHBOARD_ARITH, NOCTIVUE_DASHBOARD_ECHO, NOCTIVUE_RT_ALLOC, NOCTIVUE_RT_ALLOC_BYTES,
    NOCTIVUE_RT_ARC_ALLOC, NOCTIVUE_RT_ARC_LOAD, NOCTIVUE_RT_ARC_RELEASE, NOCTIVUE_RT_ARC_RETAIN,
    NOCTIVUE_RT_ARGS, NOCTIVUE_RT_BYTE_BUFFER_OP, NOCTIVUE_RT_CHAR_EQ, NOCTIVUE_RT_CHECKED_SDIV,
    NOCTIVUE_RT_CHECKED_SREM, NOCTIVUE_RT_CHECKED_UDIV, NOCTIVUE_RT_CHECKED_UREM,
    NOCTIVUE_RT_ENV_SET, NOCTIVUE_RT_EXIT, NOCTIVUE_RT_FREE_BYTES, NOCTIVUE_RT_FREM,
    NOCTIVUE_RT_FS_EXISTS, NOCTIVUE_RT_FS_READ_BYTES, NOCTIVUE_RT_FS_WRITE_BYTES,
    NOCTIVUE_RT_HTTP_SERVER_REGISTER, NOCTIVUE_RT_HTTP_SERVER_SHUTDOWN, NOCTIVUE_RT_IO_WRITE,
    NOCTIVUE_RT_IO_WRITELN, NOCTIVUE_RT_LIST_APPEND, NOCTIVUE_RT_LIST_GET, NOCTIVUE_RT_LOG_EMIT,
    NOCTIVUE_RT_PANIC, NOCTIVUE_RT_PRINT, NOCTIVUE_RT_REALLOC_BYTES, NOCTIVUE_RT_SLEEP_MS,
    NOCTIVUE_RT_STATIC_LOAD, NOCTIVUE_RT_STATIC_STORE, NOCTIVUE_RT_STRING_CHAR_AT,
    NOCTIVUE_RT_STRING_EQ, NOCTIVUE_RT_STR_CONCAT, NOCTIVUE_RT_STR_FROM_BOOL,
    NOCTIVUE_RT_STR_FROM_CHAR, NOCTIVUE_RT_STR_FROM_FLOAT, NOCTIVUE_RT_STR_FROM_INT,
    NOCTIVUE_RT_STR_FROM_PARTS, RUNTIME_IMPORTS,
};
use super::lower::{
    cast_value, clif_type_for_opt_with_pointer, clif_type_for_with_pointer, lower_instr,
    signature_for, FuncLowerCtx, RtRefs,
};

#[derive(Debug)]
pub enum CompileError {
    /// The bare-metal object profile accepts only an explicit scalar subset.
    FreestandingUnsupported(String),
    /// A function body contains an instruction outside Step 1's category
    /// (control flow, aggregates, managed-mode). Names the function and
    /// the instruction's `Display` form so the operator can tell exactly
    /// which Phase-3 step needs to land before this program compiles.
    UnsupportedInstr {
        function: String,
        instr: String,
        span: Option<Span>,
    },
    /// A function has zero blocks or an empty entry block with no
    /// terminator — malformed NIR reaching codegen, which should have
    /// been caught earlier in the pipeline (mirrors `VmError::MalformedCfg`'s
    /// "trap loudly" stance — this is the native backend's equivalent).
    MalformedFunction {
        function: String,
        reason: String,
    },
    Cranelift(String),
    Io(std::io::Error),
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompileError::FreestandingUnsupported(reason) => {
                write!(f, "freestanding object profile does not support {reason}")
            }
            CompileError::UnsupportedInstr {
                function, instr, ..
            } => write!(
                f,
                "native backend does not yet lower `{instr}` (in function `{function}`) — \
                 this instruction belongs to a later Phase 3 step (see NIR.md §4 / \
                 compiler/src/backends/cranelift/lower.rs's category comment)"
            ),
            CompileError::MalformedFunction { function, reason } => {
                write!(f, "malformed NIR in function `{function}`: {reason}")
            }
            CompileError::Cranelift(msg) => write!(f, "cranelift error: {msg}"),
            CompileError::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for CompileError {}

impl CompileError {
    fn source_span(&self) -> Option<Span> {
        match self {
            CompileError::UnsupportedInstr { span, .. } => span.clone(),
            _ => None,
        }
    }
}
impl From<std::io::Error> for CompileError {
    fn from(e: std::io::Error) -> Self {
        CompileError::Io(e)
    }
}

/// Module-level handles for every runtime import, mirroring
/// `abi::RUNTIME_IMPORTS` row-for-row. `declare_runtime_imports` builds
/// this by construction, so a missing row is a compile error here, not a
/// link error later.
pub struct RtIds {
    pub alloc: ClifFuncId,
    pub alloc_bytes: ClifFuncId,
    pub realloc_bytes: ClifFuncId,
    pub free_bytes: ClifFuncId,
    pub byte_buffer_op: ClifFuncId,
    pub arc_alloc: ClifFuncId,
    pub arc_retain: ClifFuncId,
    pub arc_load: ClifFuncId,
    pub arc_release: ClifFuncId,
    pub static_load: ClifFuncId,
    pub static_store: ClifFuncId,
    pub list_get: ClifFuncId,
    pub string_char_at: ClifFuncId,
    pub list_append: ClifFuncId,
    pub print: ClifFuncId,
    pub panic: ClifFuncId,
    pub str_from_parts: ClifFuncId,
    pub str_from_int: ClifFuncId,
    pub str_from_float: ClifFuncId,
    pub str_from_bool: ClifFuncId,
    pub str_from_char: ClifFuncId,
    pub str_concat: ClifFuncId,
    pub sleep_ms: ClifFuncId,
    pub exit: ClifFuncId,
    pub args: ClifFuncId,
    pub fs_exists: ClifFuncId,
    pub fs_read_bytes: ClifFuncId,
    pub fs_write_bytes: ClifFuncId,
    pub io_write: ClifFuncId,
    pub io_writeln: ClifFuncId,
    pub env_set: ClifFuncId,
    pub log_emit: ClifFuncId,
    pub http_server_register: ClifFuncId,
    pub http_server_shutdown: ClifFuncId,
    pub checked_sdiv: ClifFuncId,
    pub checked_udiv: ClifFuncId,
    pub checked_srem: ClifFuncId,
    pub checked_urem: ClifFuncId,
    pub frem: ClifFuncId,
    pub dashboard_echo: ClifFuncId,
    pub dashboard_arith: ClifFuncId,
    pub string_eq: ClifFuncId,
    pub char_eq: ClifFuncId,
}

/// Compile `module` to a native object file at `output_path`. Does not
/// link — linking to a runnable binary (against `runtime-native` and the
/// platform C runtime) is `noct-cli`'s job, since link.exe/cc invocation
/// is a toolchain concern, not a codegen concern.
pub fn compile_to_object(module: &NirModule, output_path: &Path) -> Result<(), CompileError> {
    let bytes = compile_to_object_bytes(module, &BackendOptions::default())?;
    std::fs::write(output_path, bytes)?;
    Ok(())
}

pub fn compile_to_object_bytes(
    module: &NirModule,
    options: &BackendOptions,
) -> Result<Vec<u8>, CompileError> {
    compile_object_bytes(module, options, false)
}

/// Compile the conservative bare-metal subset for x86_64-unknown-none.
/// The returned relocatable object has no Noctivue runtime imports; the
/// consumer supplies startup and any platform-specific entry handling.
pub fn compile_to_freestanding_object_bytes(
    module: &NirModule,
    options: &BackendOptions,
) -> Result<Vec<u8>, CompileError> {
    const SUPPORTED_TARGET: &str = "x86_64-unknown-none";
    let target = match &options.target {
        TargetSpec::Triple(target) => target,
        TargetSpec::Host => {
            return Err(CompileError::FreestandingUnsupported(format!(
                "an explicit `--target {SUPPORTED_TARGET}`"
            )))
        }
    };
    if target != SUPPORTED_TARGET {
        return Err(CompileError::FreestandingUnsupported(format!(
            "target `{target}`; the only supported target is `{SUPPORTED_TARGET}`"
        )));
    }
    validate_freestanding_module(module)?;
    compile_object_bytes(module, options, true)
}

fn compile_object_bytes(
    module: &NirModule,
    options: &BackendOptions,
    freestanding: bool,
) -> Result<Vec<u8>, CompileError> {
    // The default target is the host; explicit triples flow through the
    // shared backend options for cross-target object generation.
    let mut flag_builder = settings::builder();
    flag_builder
        .set("is_pic", "true")
        .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    let mut target_triple = match &options.target {
        TargetSpec::Host => target_lexicon::HOST,
        TargetSpec::Triple(triple) => triple.parse().map_err(|error| {
            CompileError::Cranelift(format!("invalid target triple `{triple}`: {error}"))
        })?,
    };
    if freestanding {
        target_triple.binary_format = target_lexicon::BinaryFormat::Elf;
    }
    match options.optimization {
        OptimizationLevel::Default => {}
        OptimizationLevel::None => flag_builder
            .set("opt_level", "none")
            .map_err(|e| CompileError::Cranelift(e.to_string()))?,
        OptimizationLevel::Speed => flag_builder
            .set("opt_level", "speed")
            .map_err(|e| CompileError::Cranelift(e.to_string()))?,
        OptimizationLevel::SpeedAndSize => flag_builder
            .set("opt_level", "speed_and_size")
            .map_err(|e| CompileError::Cranelift(e.to_string()))?,
    }
    let isa_builder = cranelift_codegen::isa::lookup(target_triple.clone()).map_err(|e| {
        CompileError::Cranelift(format!(
            "target `{target_triple}` is not supported by Cranelift: {e}"
        ))
    })?;
    let isa = isa_builder
        .finish(settings::Flags::new(flag_builder))
        .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    let call_conv = isa.default_call_conv();
    let pointer_type = isa.pointer_type();
    let native_signature = |function: &crate::nir::module::NirFunction| {
        signature_for(&function.sig, call_conv, pointer_type).map_err(|reason| {
            CompileError::UnsupportedInstr {
                function: function.name.clone(),
                instr: reason,
                span: None,
            }
        })
    };

    let object_builder = ObjectBuilder::new(
        isa,
        "noctivue_module",
        cranelift_module::default_libcall_names(),
    )
    .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    let mut obj_module = ObjectModule::new(object_builder);

    // Hosted objects retain the shared runtime ABI; bare-metal objects
    // deliberately declare no runtime imports.
    let rt_ids = if freestanding {
        None
    } else {
        Some(declare_runtime_imports(&mut obj_module, call_conv)?)
    };

    // The interpreter reports a missing `main` at runtime (E1000);
    // native rejects it at compile time instead — louder, not divergent
    // (a program without `main` cannot run on ANY backend).
    if !module.functions.iter().any(|f| f.name == "main") {
        return Err(CompileError::MalformedFunction {
            function: "main".to_string(),
            reason: "no `main` function found in module".to_string(),
        });
    }

    // Pass 1: declare every NIR function's signature so calls resolve
    // regardless of source/declaration order (mirrors NIR lowering's own
    // two-pass func_infos collection in `lowering.rs`). The entry goes in
    // under its native symbol with the entry signature (see the
    // entry-convention note above, mirrored in `compile_function`).
    let mut clif_funcs: HashMap<NirFuncId, ClifFuncId> = HashMap::new();
    for nir_func in &module.functions {
        if nir_func.is_extern && nir_func.name == "main" {
            return Err(CompileError::MalformedFunction {
                function: nir_func.name.clone(),
                reason: "an imported C function cannot be the program entry point".to_string(),
            });
        }
        let is_entry = nir_func.name == "main";
        let (sym, sig, linkage) = if nir_func.is_extern {
            (
                nir_func.name.clone(),
                native_signature(nir_func)?,
                Linkage::Import,
            )
        } else if is_entry {
            let mut signature = Signature::new(call_conv);
            signature.returns.push(AbiParam::new(clif_types::I64));
            ("noctivue_main".to_string(), signature, Linkage::Export)
        } else if nir_func.is_exported {
            (
                nir_func.name.clone(),
                native_signature(nir_func)?,
                Linkage::Export,
            )
        } else {
            (
                nir_func.name.clone(),
                native_signature(nir_func)?,
                Linkage::Local,
            )
        };
        let clif_id = obj_module
            .declare_function(&sym, linkage, &sig)
            .map_err(|e| CompileError::Cranelift(e.to_string()))?;
        clif_funcs.insert(nir_func.id, clif_id);
    }

    // Pass 2: lower each function body.
    let mut fb_ctx = FunctionBuilderContext::new();
    for nir_func in &module.functions {
        if nir_func.is_extern {
            continue;
        }
        compile_function(
            &mut obj_module,
            &mut fb_ctx,
            nir_func,
            &clif_funcs,
            call_conv,
            pointer_type,
            rt_ids.as_ref(),
            &module.struct_fields,
        )?;
    }

    let product = obj_module.finish();
    let bytes = product
        .emit()
        .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    Ok(bytes)
}

fn validate_freestanding_module(module: &NirModule) -> Result<(), CompileError> {
    let unsupported = |reason: String| CompileError::FreestandingUnsupported(reason);
    if !module.type_defs.is_empty()
        || !module.struct_fields.is_empty()
        || !module.repr_c_structs.is_empty()
    {
        return Err(unsupported("aggregate or user-defined types".to_string()));
    }

    let scalar_type = |ty: &Ty| {
        matches!(
            ty,
            Ty::Int
                | Ty::UInt
                | Ty::Int8
                | Ty::UInt8
                | Ty::Int16
                | Ty::UInt16
                | Ty::Int32
                | Ty::UInt32
                | Ty::Float
                | Ty::Float32
                | Ty::Bool
                | Ty::Char
                | Ty::String
                | Ty::Unit
                | Ty::Pointer(_, _)
                | Ty::Reference(_, _)
        )
    };
    if module.functions.is_empty()
        || !module
            .functions
            .iter()
            .any(|function| function.name == "main")
    {
        return Err(unsupported("a module without `main`".to_string()));
    }
    for function in &module.functions {
        if function.is_extern {
            return Err(unsupported(format!(
                "external function `{}`",
                function.name
            )));
        }
        if function.sig.mode != crate::nir::types::Mode::Native
            || function
                .sig
                .params
                .iter()
                .any(|ty| ty.mode != crate::nir::types::Mode::Native || !scalar_type(&ty.inner))
            || function.sig.ret.mode != crate::nir::types::Mode::Native
            || !scalar_type(&function.sig.ret.inner)
        {
            return Err(unsupported(format!(
                "non-scalar or managed signature for `{}`",
                function.name
            )));
        }
        if function.name == "main"
            && (!function.sig.params.is_empty()
                || !matches!(function.sig.ret.inner, Ty::Unit | Ty::Int))
        {
            return Err(unsupported(
                "`main` must return `Unit` or `Int` and take no parameters".to_string(),
            ));
        }

        let value_types = collect_value_types(function, &function.name)?;
        let value_is_scalar =
            |value: &ValueId| value_types.get(value).is_some_and(|ty| scalar_type(ty));
        let value_is_native = |value: &ValueId| {
            value_types
                .get(value)
                .is_some_and(|ty| scalar_type(ty) || matches!(ty, Ty::Fn(_, _)))
        };
        for block in &function.blocks {
            for instruction in block.instrs.iter().chain(block.terminator.iter()) {
                let accepted = match instruction {
                    Instr::Const { value, ty, .. } => {
                        ty.mode == crate::nir::types::Mode::Native
                            && scalar_type(&ty.inner)
                            && matches!(
                                (value, &ty.inner),
                                (ConstValue::Int(_), Ty::Int)
                                    | (ConstValue::Bool(_), Ty::Bool)
                                    | (ConstValue::Null, Ty::Pointer(_, _))
                                    | (ConstValue::Unit, Ty::Unit)
                            )
                    }
                    Instr::Add { ty, .. }
                    | Instr::Sub { ty, .. }
                    | Instr::Mul { ty, .. }
                    | Instr::Neg { ty, .. } => {
                        ty.mode == crate::nir::types::Mode::Native && ty.inner == Ty::Int
                    }
                    Instr::ICmp { lhs, rhs, .. } => {
                        value_is_scalar(lhs)
                            && value_is_scalar(rhs)
                            && value_types.get(lhs) == value_types.get(rhs)
                    }
                    Instr::LayoutOf { .. } => true,
                    Instr::Not { src, .. } => {
                        value_types.get(src).is_some_and(|ty| ty == &Ty::Bool)
                    }
                    Instr::Move { src, .. } => value_is_native(src),
                    Instr::StackAlloc { ty, .. } | Instr::Load { ty, .. } => {
                        ty.mode == crate::nir::types::Mode::Native && scalar_type(&ty.inner)
                    }
                    Instr::Store { val, .. } => value_is_scalar(val),
                    Instr::Phi { incoming, ty, .. } => {
                        ty.mode == crate::nir::types::Mode::Native
                            && scalar_type(&ty.inner)
                            && incoming.iter().all(|(value, _)| value_is_scalar(value))
                    }
                    Instr::Branch { .. } => true,
                    Instr::CondBranch { cond, .. } => {
                        value_types.get(cond).is_some_and(|ty| ty == &Ty::Bool)
                    }
                    Instr::Return { val } => val.map_or(true, |value| {
                        value_types.get(&value) == Some(&function.sig.ret.inner)
                    }),
                    Instr::Call {
                        func, args, ret_ty, ..
                    } => module.get_function_by_id(*func).is_some_and(|callee| {
                        !callee.is_extern
                            && ret_ty.mode == crate::nir::types::Mode::Native
                            && scalar_type(&ret_ty.inner)
                            && args.len() == callee.sig.params.len()
                            && args.iter().all(value_is_scalar)
                    }),
                    Instr::ClosureNew {
                        func, captured, ty, ..
                    } => {
                        captured.is_empty()
                            && ty.mode == crate::nir::types::Mode::Native
                            && matches!(
                                &ty.inner,
                                Ty::Fn(params, result)
                                    if module.get_function_by_id(*func).is_some_and(|callee| {
                                        !callee.is_extern
                                            && callee.sig.params.len() == params.len()
                                            && callee.sig.params.iter().zip(params).all(
                                                |(actual, expected)| actual.inner == *expected
                                            )
                                            && callee.sig.ret.inner == **result
                                    })
                            )
                    }
                    Instr::CallIndirect {
                        func_ptr,
                        args,
                        ret_ty,
                        ..
                    } => value_types
                        .get(func_ptr)
                        .is_some_and(|func_ty| match func_ty {
                            Ty::Fn(params, result) => {
                                params.len() == args.len()
                                    && params
                                        .iter()
                                        .zip(args)
                                        .all(|(param, arg)| value_types.get(arg) == Some(param))
                                    && result.as_ref() == &ret_ty.inner
                                    && args.iter().all(value_is_scalar)
                                    && scalar_type(&ret_ty.inner)
                            }
                            _ => false,
                        }),
                    _ => false,
                };
                if !accepted {
                    return Err(unsupported(format!(
                        "instruction `{instruction}` in function `{}`",
                        function.name
                    )));
                }
            }
        }
    }
    Ok(())
}

pub struct CraneliftBackend;

impl CodegenBackend for CraneliftBackend {
    fn compile(
        &self,
        module: &NirModule,
        options: &BackendOptions,
    ) -> Result<BackendArtifact, BackendError> {
        if let Some(issue) = target_support_issue(module, options) {
            return Err(BackendError::new("cranelift", issue));
        }
        let target = match &options.target {
            TargetSpec::Host => target_lexicon::HOST.to_string(),
            TargetSpec::Triple(triple) => triple.clone(),
        };
        let bytes = compile_to_object_bytes(module, options).map_err(|error| {
            BackendError::new("cranelift", error.to_string()).with_span(error.source_span())
        })?;
        Ok(BackendArtifact {
            format: ArtifactFormat::NativeObject,
            target,
            bytes,
        })
    }
}

/// Declare every row of `abi::RUNTIME_IMPORTS` as an imported function.
/// Adding a runtime helper is one table row plus one struct field — this
/// function maps rows to fields by the `NOCTIVUE_RT_*` name constants, so
/// a rename on either side fails to compile instead of silently leaving
/// a helper undeclared.
fn declare_runtime_imports(
    module: &mut ObjectModule,
    call_conv: CallConv,
) -> Result<RtIds, CompileError> {
    let mut ids: HashMap<&str, ClifFuncId> = HashMap::new();
    for &(name, params, returns) in RUNTIME_IMPORTS {
        let mut sig = Signature::new(call_conv);
        for p in params {
            sig.params.push(AbiParam::new(*p));
        }
        for r in returns {
            sig.returns.push(AbiParam::new(*r));
        }
        let id = module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| CompileError::Cranelift(e.to_string()))?;
        ids.insert(name, id);
    }
    let get = |name: &str| {
        *ids.get(name).unwrap_or_else(|| {
            panic!("runtime import `{name}` declared above but missing from the id map — declare_runtime_imports drifted from abi::RUNTIME_IMPORTS")
        })
    };
    Ok(RtIds {
        alloc: get(NOCTIVUE_RT_ALLOC),
        alloc_bytes: get(NOCTIVUE_RT_ALLOC_BYTES),
        realloc_bytes: get(NOCTIVUE_RT_REALLOC_BYTES),
        free_bytes: get(NOCTIVUE_RT_FREE_BYTES),
        byte_buffer_op: get(NOCTIVUE_RT_BYTE_BUFFER_OP),
        arc_alloc: get(NOCTIVUE_RT_ARC_ALLOC),
        arc_retain: get(NOCTIVUE_RT_ARC_RETAIN),
        arc_load: get(NOCTIVUE_RT_ARC_LOAD),
        arc_release: get(NOCTIVUE_RT_ARC_RELEASE),
        static_load: get(NOCTIVUE_RT_STATIC_LOAD),
        static_store: get(NOCTIVUE_RT_STATIC_STORE),
        list_get: get(NOCTIVUE_RT_LIST_GET),
        string_char_at: get(NOCTIVUE_RT_STRING_CHAR_AT),
        list_append: get(NOCTIVUE_RT_LIST_APPEND),
        print: get(NOCTIVUE_RT_PRINT),
        panic: get(NOCTIVUE_RT_PANIC),
        str_from_parts: get(NOCTIVUE_RT_STR_FROM_PARTS),
        str_from_int: get(NOCTIVUE_RT_STR_FROM_INT),
        str_from_float: get(NOCTIVUE_RT_STR_FROM_FLOAT),
        str_from_bool: get(NOCTIVUE_RT_STR_FROM_BOOL),
        str_from_char: get(NOCTIVUE_RT_STR_FROM_CHAR),
        str_concat: get(NOCTIVUE_RT_STR_CONCAT),
        sleep_ms: get(NOCTIVUE_RT_SLEEP_MS),
        exit: get(NOCTIVUE_RT_EXIT),
        args: get(NOCTIVUE_RT_ARGS),
        fs_exists: get(NOCTIVUE_RT_FS_EXISTS),
        fs_read_bytes: get(NOCTIVUE_RT_FS_READ_BYTES),
        fs_write_bytes: get(NOCTIVUE_RT_FS_WRITE_BYTES),
        io_write: get(NOCTIVUE_RT_IO_WRITE),
        io_writeln: get(NOCTIVUE_RT_IO_WRITELN),
        env_set: get(NOCTIVUE_RT_ENV_SET),
        log_emit: get(NOCTIVUE_RT_LOG_EMIT),
        http_server_register: get(NOCTIVUE_RT_HTTP_SERVER_REGISTER),
        http_server_shutdown: get(NOCTIVUE_RT_HTTP_SERVER_SHUTDOWN),
        checked_sdiv: get(NOCTIVUE_RT_CHECKED_SDIV),
        checked_udiv: get(NOCTIVUE_RT_CHECKED_UDIV),
        checked_srem: get(NOCTIVUE_RT_CHECKED_SREM),
        checked_urem: get(NOCTIVUE_RT_CHECKED_UREM),
        frem: get(NOCTIVUE_RT_FREM),
        dashboard_echo: get(NOCTIVUE_DASHBOARD_ECHO),
        dashboard_arith: get(NOCTIVUE_DASHBOARD_ARITH),
        string_eq: get(NOCTIVUE_RT_STRING_EQ),
        char_eq: get(NOCTIVUE_RT_CHAR_EQ),
    })
}

/// Sanitize a NIR function name for use inside a `.rodata` symbol name
/// (`declare_data` takes any `&str`, but keeping object symbols
/// assembler-clean avoids surprises on stricter targets later).
fn sanitize_symbol(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Scope pre-check: is this instruction inside the handled set at all?
/// Runs over the whole function BEFORE declaring or lowering anything,
/// so out-of-scope programs always fail with a clean `UnsupportedInstr`
/// naming the real instruction — never with a downstream artifact
/// (undeclared-variable panic, verifier error) caused by partial
/// lowering.
///
/// KEEP IN SYNC with `lower_instr`'s arms + the terminator dispatch in
/// `compile_function` (including this file's `Phi` handling): every
/// `true` arm there needs `true` here and vice versa. `Phi` is `true`
/// (consumed structurally, never lowered). Variant-internal conditions
/// (`ToString` of `Char`, arithmetic on impossible types) stay the
/// lowerer's business — they fail cleanly there. Drift fails loud in
/// both directions: valid code rejected (happy-path tests go red) or
/// clean errors preserved.
fn is_supported(instr: &Instr) -> bool {
    match instr {
        Instr::Const { .. }
        | Instr::FuncRef { .. }
        | Instr::Move { .. }
        | Instr::Add { .. }
        | Instr::Sub { .. }
        | Instr::PointerOffset { .. }
        | Instr::PointerDifference { .. }
        | Instr::Mul { .. }
        | Instr::Div { .. }
        | Instr::Rem { .. }
        | Instr::Neg { .. }
        | Instr::Not { .. }
        | Instr::BitNot { .. }
        | Instr::Bitwise { .. }
        | Instr::Cast { .. }
        | Instr::ICmp { .. }
        | Instr::FCmp { .. }
        | Instr::ToString { .. }
        | Instr::Call { .. }
        | Instr::CallIndirect { .. }
        | Instr::ClosureNew { .. }
        | Instr::StackAlloc { .. }
        | Instr::Load { .. }
        | Instr::Store { .. }
        | Instr::RawAlloc { .. }
        | Instr::RawRealloc { .. }
        | Instr::RawFree { .. }
        | Instr::ByteBuffer { .. }
        | Instr::HeapAlloc { .. }
        | Instr::ArcRetain { .. }
        | Instr::ArcLoad { .. }
        | Instr::ArcId { .. }
        | Instr::ArcRelease { .. }
        | Instr::StaticLoad { .. }
        | Instr::StaticStore { .. }
        | Instr::StructNew { .. }
        | Instr::FieldGet { .. }
        | Instr::FieldSet { .. }
        | Instr::ListLen { .. }
        | Instr::ListIndex { .. }
        | Instr::ListAppend { .. }
        | Instr::EnumTag { .. }
        | Instr::EnumPayload { .. }
        | Instr::EnumNew { .. }
        | Instr::OptionNone { .. }
        | Instr::OptionSome { .. }
        | Instr::ResultOk { .. }
        | Instr::ResultErr { .. }
        | Instr::TryUnwrap { .. }
        | Instr::Print { .. }
        | Instr::Sleep { .. }
        | Instr::ProcessArgs { .. }
        | Instr::ProcessExit { .. }
        | Instr::FsExists { .. }
        | Instr::FsReadBytes { .. }
        | Instr::FsWriteBytes { .. }
        | Instr::IoWrite { .. }
        | Instr::IoWriteLn { .. }
        | Instr::EnvSet { .. }
        | Instr::LogEmit { .. }
        | Instr::HttpServerRegister { .. }
        | Instr::HttpServerShutdown { .. }
        | Instr::LayoutOf { .. }
        | Instr::Phi { .. }
        | Instr::Branch { .. }
        | Instr::CondBranch { .. }
        | Instr::Unreachable
        | Instr::Return { .. }
        | Instr::EarlyReturn { .. } => true,
        _ => false,
    }
}

/// Return the first NIR feature this backend cannot lower. Used by the
/// automatic planner before it chooses a backend; compilation remains the
/// authority for detailed malformed-NIR diagnostics.
pub fn support_issue(module: &NirModule) -> Option<String> {
    for name in &module.repr_c_structs {
        let Some(fields) = module.struct_fields.get(name) else {
            return Some(format!("missing layout for repr(C) struct `{name}`"));
        };
        if let Some((field, ty)) = fields
            .iter()
            .find(|(_, ty)| !super::super::is_c_abi_type(ty, false))
        {
            return Some(format!(
                "field `{field}` of repr(C) struct `{name}` has unsupported C layout type `{ty}`"
            ));
        }
    }
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main");
    match main {
        None => return Some("module has no `main` entry point".to_string()),
        Some(function) if function.is_extern => {
            return Some("`main` cannot be an imported C function".to_string())
        }

        Some(function) if !function.sig.params.is_empty() => {
            return Some("native `main` cannot have parameters".to_string())
        }
        _ => {}
    }

    for function in &module.functions {
        if function.is_extern
            && (function
                .sig
                .params
                .iter()
                .any(|ty| !super::super::is_c_abi_import_type(&ty.inner, false))
                || !super::super::is_c_abi_import_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported C ABI signature",
                function.name
            ));
        }
        if function.is_exported
            && (function
                .sig
                .params
                .iter()
                .any(|ty| !super::super::is_c_abi_type(&ty.inner, false))
                || !super::super::is_c_abi_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported C ABI signature; aggregate values must use `Ptr<T>`",
                function.name
            ));
        }
        if function.is_exported
            && (function.is_extern
                || function.name == "main"
                || function.sig.mode != crate::nir::types::Mode::Native
                || function
                    .sig
                    .params
                    .iter()
                    .any(|ty| !super::super::is_c_abi_type(&ty.inner, false))
                || !super::super::is_c_abi_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported exported C ABI signature",
                function.name
            ));
        }
        for ty in function
            .sig
            .params
            .iter()
            .map(|ty| &ty.inner)
            .chain(std::iter::once(&function.sig.ret.inner))
        {
            if !(ty.is_integer()
                || ty.is_float()
                || matches!(
                    ty,
                    Ty::Bool
                        | Ty::Char
                        | Ty::String
                        | Ty::Unit
                        | Ty::Pointer(_, _)
                        | Ty::Reference(_, _)
                        | Ty::Fn(_, _)
                        | Ty::Named(_, _)
                        | Ty::List(_)
                        | Ty::Tuple(_)
                        | Ty::Option(_)
                        | Ty::Result(_, _)
                ))
            {
                return Some(format!(
                    "function `{}` uses unsupported type `{ty}`",
                    function.name
                ));
            }
        }
        if function.is_extern {
            continue;
        }
        if function.blocks.is_empty() {
            return Some(format!("function `{}` has no blocks", function.name));
        }
        let value_types = match collect_value_types(function, &function.name) {
            Ok(types) => types,
            Err(error) => return Some(error.to_string()),
        };
        for (index, block) in function.blocks.iter().enumerate() {
            if index != 0 && !block.params.is_empty() {
                return Some(format!(
                    "block {} in function `{}` has unsupported block parameters",
                    block.id, function.name
                ));
            }
            for instr in block.instrs.iter().chain(block.terminator.iter()) {
                if !is_supported(instr) {
                    return Some(format!("`{instr}` in function `{}`", function.name));
                }
                if let Instr::ToString { src, from_ty, .. } = instr {
                    let inferred_ty = if matches!(from_ty, Ty::Unknown) {
                        value_types.get(src).unwrap_or(from_ty)
                    } else {
                        from_ty
                    };
                    if !(inferred_ty.is_integer()
                        || inferred_ty.is_float()
                        || matches!(inferred_ty, Ty::Bool | Ty::Char | Ty::String))
                    {
                        return Some(format!(
                            "ToString of `{inferred_ty}` in function `{}`",
                            function.name
                        ));
                    }
                }
            }
        }
    }
    None
}

pub fn target_support_issue(module: &NirModule, options: &BackendOptions) -> Option<String> {
    if !module.repr_c_structs.is_empty() {
        match crate::backends::target_pointer_width(options) {
            Ok(64) => {}
            Ok(width) => {
                return Some(format!(
                    "Cranelift repr(C) layout currently supports 64-bit targets, not {width}-bit targets"
                ))
            }
            Err(error) => return Some(error.message),
        }
    }
    let target_triple = match &options.target {
        TargetSpec::Host => target_lexicon::HOST,
        TargetSpec::Triple(triple) => match triple.parse::<target_lexicon::Triple>() {
            Ok(triple) => triple,
            Err(error) => return Some(format!("invalid target triple: {error}")),
        },
    };
    let isa_builder = match cranelift_codegen::isa::lookup(target_triple) {
        Ok(builder) => builder,
        Err(error) => return Some(error.to_string()),
    };
    isa_builder
        .finish(settings::Flags::new(settings::builder()))
        .err()
        .map(|error| error.to_string())
}

/// Map every ValueId in the function to its static `Ty`, for
/// `declare_var` (Cranelift `Variable`s need a declared type up front).
/// Sources: entry-block params, then each defining instruction's own
/// type. `Move` needs no lookup when its dst is already known (`Assign`
/// reuses the variable's id — same variable, same type); a fresh-dst
/// `Move` takes its src's type, DEFERRING to the fixpoint when the src
/// is not yet recorded (block-vec order is not dominance order — a merge
/// can precede its arms — and unhandled definers are skipped, so a
/// missing src here proves nothing; erroring here misfires on valid
/// programs, observed in practice).
///
/// MAINTENANCE OBLIGATION: any instruction added to `lower_instr`'s
/// handled set MUST gain an arm here AND in `is_supported`, or its dst
/// stays undeclared and the first use panics honestly (see
/// `FuncLowerCtx::get`). Unhandled (Step-3+) instructions need no arm:
/// the pre-check rejects the function before collection runs.
fn merge_phi_types(left: &Ty, right: &Ty) -> Option<Ty> {
    match (left, right) {
        (Ty::Unknown, ty) | (ty, Ty::Unknown) => Some(ty.clone()),
        (Ty::Option(left), Ty::Option(right)) => {
            Some(Ty::Option(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::Result(left_ok, left_err), Ty::Result(right_ok, right_err)) => Some(Ty::Result(
            Box::new(merge_phi_types(left_ok, right_ok)?),
            Box::new(merge_phi_types(left_err, right_err)?),
        )),
        (Ty::List(left), Ty::List(right)) => {
            Some(Ty::List(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::Tuple(left), Ty::Tuple(right)) if left.len() == right.len() => Some(Ty::Tuple(
            left.iter()
                .zip(right)
                .map(|(left, right)| merge_phi_types(left, right))
                .collect::<Option<Vec<_>>>()?,
        )),
        (Ty::Named(left_name, left_args), Ty::Named(right_name, right_args))
            if left_name == right_name && left_args.len() == right_args.len() =>
        {
            Some(Ty::Named(
                left_name.clone(),
                left_args
                    .iter()
                    .zip(right_args)
                    .map(|(left, right)| merge_phi_types(left, right))
                    .collect::<Option<Vec<_>>>()?,
            ))
        }
        (Ty::Fn(left_args, left_ret), Ty::Fn(right_args, right_ret))
            if left_args.len() == right_args.len() =>
        {
            Some(Ty::Fn(
                left_args
                    .iter()
                    .zip(right_args)
                    .map(|(left, right)| merge_phi_types(left, right))
                    .collect::<Option<Vec<_>>>()?,
                Box::new(merge_phi_types(left_ret, right_ret)?),
            ))
        }
        _ if left == right => Some(left.clone()),
        _ => None,
    }
}

fn collect_value_types(
    nir_func: &crate::nir::module::NirFunction,
    function: &str,
) -> Result<HashMap<ValueId, Ty>, CompileError> {
    let mut types: HashMap<ValueId, Ty> = HashMap::new();
    let malformed = |reason: String| CompileError::MalformedFunction {
        function: function.to_string(),
        reason,
    };

    // `HashMap::insert` returns the old value — every arm below must end
    // in `;` (or braces) so the match evaluates to `()`, not `Option<Ty>`.
    // Phis whose declared type is `Unknown` (the frontend leaves some
    // merge types unresolved — e.g. break-path merges) resolve from
    // their incoming values instead, to a fixpoint AFTER the main walk
    // (incoming values are often defined in later-positioned blocks,
    // e.g. loop bodies after headers — a single forward pass cannot see
    // them yet). Incoming types are unified recursively, allowing nested
    // Unknowns to resolve while rejecting concrete disagreements.
    let mut pending_phis: Vec<(ValueId, Vec<ValueId>)> = Vec::new();
    let mut pending_moves: Vec<(ValueId, ValueId)> = Vec::new();

    for block in &nir_func.blocks {
        for (val_id, ty) in &block.params {
            types.insert(*val_id, ty.inner.clone());
        }
        for instr in &block.instrs {
            match instr {
                Instr::Const { dst, value, ty } => {
                    let inferred = match value {
                        ConstValue::Int(_) => Ty::Int,
                        ConstValue::Float(_) => Ty::Float,
                        ConstValue::Bool(_) => Ty::Bool,
                        ConstValue::Unit => Ty::Unit,
                        ConstValue::String(_) => Ty::String,
                        ConstValue::Char(_) => Ty::Char,
                        ConstValue::Null => ty.inner.clone(),
                    };
                    let const_ty = match (value, &ty.inner) {
                        (ConstValue::Int(_), ty) if ty.is_integer() => ty.clone(),
                        (ConstValue::Float(_), ty) if ty.is_float() => ty.clone(),
                        _ => inferred,
                    };
                    types.insert(*dst, const_ty);
                }
                Instr::Add { dst, ty, .. }
                | Instr::Sub { dst, ty, .. }
                | Instr::PointerOffset {
                    dst,
                    pointer_ty: ty,
                    ..
                }
                | Instr::Mul { dst, ty, .. }
                | Instr::Div { dst, ty, .. }
                | Instr::Rem { dst, ty, .. }
                | Instr::Neg { dst, ty, .. }
                | Instr::BitNot { dst, ty, .. }
                | Instr::Bitwise { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::Cast { dst, to_ty, .. } => {
                    types.insert(*dst, to_ty.inner.clone());
                }
                Instr::PointerDifference { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::Not { dst, .. } | Instr::ICmp { dst, .. } | Instr::FCmp { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::Call { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::HeapAlloc { dst, ty, .. }
                | Instr::RawAlloc { dst, ty, .. }
                | Instr::RawRealloc { dst, ty, .. }
                | Instr::ByteBuffer { dst, ty, .. }
                | Instr::ArcLoad { dst, ty, .. }
                | Instr::Load { dst, ty, .. }
                | Instr::StaticLoad { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::StackAlloc { dst, ty } => {
                    types.insert(*dst, Ty::Pointer(Box::new(ty.inner.clone()), false));
                }
                Instr::ArcId { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::FuncRef { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ClosureNew { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::CallIndirect { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::ToString { dst, .. } => {
                    types.insert(*dst, Ty::String);
                }
                Instr::StructNew { dst, ty, .. }
                | Instr::FieldGet { dst, ty, .. }
                | Instr::OptionNone { dst, ty }
                | Instr::OptionSome { dst, ty, .. }
                | Instr::ResultOk { dst, ty, .. }
                | Instr::ResultErr { dst, ty, .. }
                | Instr::EnumNew { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::FieldSet { dst, obj, .. } => {
                    if let Some(ty) = types.get(obj).cloned() {
                        types.insert(*dst, ty);
                    }
                }
                Instr::EnumTag { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::EnumPayload { dst, src, ty, .. } => {
                    let inferred = match (&ty.inner, types.get(src)) {
                        (Ty::Unknown, Some(Ty::Option(inner))) => Some(inner.as_ref().clone()),
                        (Ty::Unknown, Some(Ty::Result(ok, err))) if ok == err => {
                            Some(ok.as_ref().clone())
                        }
                        (known, _) if !matches!(known, Ty::Unknown) => Some(known.clone()),
                        _ => None,
                    };
                    if let Some(inferred) = inferred {
                        types.insert(*dst, inferred);
                    }
                }
                Instr::TryUnwrap { dst, src, ty } => {
                    let inferred = if matches!(ty.inner, Ty::Unknown) {
                        match types.get(src) {
                            Some(Ty::Option(inner)) => inner.as_ref().clone(),
                            Some(Ty::Result(ok, _)) => ok.as_ref().clone(),
                            _ => Ty::Unknown,
                        }
                    } else {
                        ty.inner.clone()
                    };
                    types.insert(*dst, inferred);
                }
                Instr::ListIndex { dst, src, ty, .. } => {
                    if !matches!(ty.inner, Ty::Unknown) {
                        types.insert(*dst, ty.inner.clone());
                    } else if let Some(Ty::List(element)) = types.get(src) {
                        types.insert(*dst, (**element).clone());
                    } else if let Some(Ty::Tuple(elements)) = types.get(src) {
                        if let Some(element) = elements.first() {
                            types.insert(*dst, element.clone());
                        }
                    }
                }
                Instr::ListAppend {
                    dst, element_ty, ..
                } => {
                    types.insert(*dst, Ty::List(Box::new(element_ty.inner.clone())));
                }
                Instr::ListLen { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::ProcessArgs { dst } => {
                    types.insert(*dst, Ty::List(Box::new(Ty::String)));
                }
                Instr::FsReadBytes { dst, .. } => {
                    types.insert(
                        *dst,
                        Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String)),
                    );
                }
                Instr::FsWriteBytes { dst, .. } => {
                    types.insert(*dst, Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)));
                }
                Instr::FsExists { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::Phi {
                    dst, ty, incoming, ..
                } => {
                    if matches!(ty.inner, Ty::Unknown) {
                        pending_phis.push((*dst, incoming.iter().map(|(v, _)| *v).collect()));
                    } else {
                        types.insert(*dst, ty.inner.clone());
                    }
                }
                Instr::Move { dst, src } => {
                    if !types.contains_key(dst) {
                        match types.get(src).cloned() {
                            Some(src_ty) => {
                                types.insert(*dst, src_ty);
                            }
                            // Src not yet recorded (later-positioned def,
                            // or def by a skipped unhandled instruction):
                            // defer, don't diagnose — the fixpoint sorts
                            // out order; the pre-check already rejected
                            // out-of-scope programs before this ran.
                            None => pending_moves.push((*dst, *src)),
                        }
                    }
                }
                Instr::LayoutOf { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                _ => {}
            }
        }
    }

    // Validate available incoming types recursively: Unknowns can be
    // reconciled inside wrappers, but incompatible concrete types cannot.
    for (dst, incoming_ids) in &pending_phis {
        let mut merged_ty: Option<Ty> = None;
        for ty in incoming_ids.iter().filter_map(|value| types.get(value)) {
            merged_ty = Some(match merged_ty {
                Some(previous) => merge_phi_types(&previous, ty).ok_or_else(|| {
                    malformed(format!(
                        "Phi {dst} merges disagreeing incoming types (malformed NIR — \
                         a merge must join same-typed values)"
                    ))
                })?,
                None => ty.clone(),
            });
        }
    }

    // Combined fixpoint over Unknown-typed Phis and deferred Moves (see
    // their notes above). Types only ever get ADDED, so this terminates:
    // each pass resolves at least one entry or the loop ends. Leftovers
    // reference never-defined values — genuinely malformed NIR (the
    // pre-check already filtered out-of-scope programs, so anything left
    // here is broken input, not a backend gap).
    while !pending_phis.is_empty() || !pending_moves.is_empty() {
        let before = pending_phis.len() + pending_moves.len();
        pending_moves.retain(|(dst, src)| match types.get(src).cloned() {
            Some(src_ty) => {
                types.insert(*dst, src_ty);
                false
            }
            None => true,
        });
        let mut phi_type_conflict = None;
        pending_phis.retain(|(dst, incoming_ids)| {
            let mut merged_ty: Option<Ty> = None;
            for ty in incoming_ids.iter().filter_map(|value| types.get(value)) {
                merged_ty = match merged_ty {
                    Some(previous) => merge_phi_types(&previous, ty),
                    None => Some(ty.clone()),
                };
                if merged_ty.is_none() {
                    phi_type_conflict = Some(*dst);
                    return true;
                }
            }
            let Some(merged_ty) = merged_ty else {
                // None of the incoming values are typed yet — retry next pass.
                return true;
            };
            types.insert(*dst, merged_ty.clone());
            for value in incoming_ids {
                if let Some(previous) = types.get(value).cloned() {
                    if let Some(refined) = merge_phi_types(&previous, &merged_ty) {
                        types.insert(*value, refined);
                    }
                }
            }
            false
        });
        if let Some(dst) = phi_type_conflict {
            return Err(malformed(format!(
                "Phi {dst} merges disagreeing incoming types (malformed NIR — \
                 a merge must join same-typed values)"
            )));
        }
        if pending_phis.len() + pending_moves.len() == before {
            // No progress: genuinely unresolvable references (at least one
            // list is non-empty — that is the loop condition). Fail loudly
            // naming the first, never default.
            if let Some((dst, src)) = pending_moves.first() {
                return Err(malformed(format!(
                    "Move to {dst} reads {src}, which is never defined \
                     (malformed NIR — use before definition)"
                )));
            }
            let (dst, _) = &pending_phis[0];
            return Err(malformed(format!(
                "Phi {dst} has Unknown type and unresolvable incoming types \
                 (cyclic or undefined values — malformed NIR)"
            )));
        }
    }
    Ok(types)
}

fn compile_function(
    obj_module: &mut ObjectModule,
    fb_ctx: &mut FunctionBuilderContext,
    nir_func: &crate::nir::module::NirFunction,
    clif_funcs: &HashMap<NirFuncId, ClifFuncId>,
    call_conv: CallConv,
    pointer_type: cranelift_codegen::ir::Type,
    rt_ids: Option<&RtIds>,
    struct_fields: &HashMap<String, Vec<(String, Ty)>>,
) -> Result<(), CompileError> {
    let clif_id = *clif_funcs.get(&nir_func.id).expect("declared in pass 1");
    // Entry signature override — must match pass 1 exactly (same branch,
    // same shape); a drift here is a verifier error naming the function,
    // not silent corruption.
    let is_entry = nir_func.name == "main";
    let sig = if is_entry {
        if !nir_func.sig.params.is_empty() {
            return Err(CompileError::UnsupportedInstr {
                function: nir_func.name.clone(),
                instr: "main with parameters (native has no argv story yet)".to_string(),
                span: nir_func.first_source_span().cloned(),
            });
        }
        let mut signature = Signature::new(call_conv);
        signature.returns.push(AbiParam::new(clif_types::I64));
        signature
    } else {
        signature_for(&nir_func.sig, call_conv, pointer_type).map_err(|reason| {
            CompileError::UnsupportedInstr {
                function: nir_func.name.clone(),
                instr: reason,
                span: nir_func.first_source_span().cloned(),
            }
        })?
    };

    let mut ctx = Context::new();
    ctx.func.signature = sig;
    ctx.func.name = UserFuncName::user(0, clif_id.as_u32());

    if nir_func.blocks.is_empty() {
        return Err(CompileError::MalformedFunction {
            function: nir_func.name.clone(),
            reason: "no blocks".to_string(),
        });
    }

    // Scope pre-check FIRST (see `is_supported`): out-of-scope programs
    // fail here with a clean error naming the real instruction, before
    // declaration/lowering can produce downstream artifacts for them.
    for block in &nir_func.blocks {
        for instr in block.instrs.iter().chain(block.terminator.as_ref()) {
            if !is_supported(instr) {
                return Err(CompileError::UnsupportedInstr {
                    function: nir_func.name.clone(),
                    instr: format!("{instr}"),
                    span: nir_func.span_for_instr(instr).cloned(),
                });
            }
        }
    }
    // `NirFunction::entry_block()` returns `blocks.first()` — the entry
    // always occupies index 0. Step 2 lowers every block, so this is the
    // only place that still singles out "the" entry: for binding
    // function params and for the native-entry return convention.
    let entry_nir_id = nir_func.blocks[0].id;

    // ValueId -> static Ty for `declare_var` (see `collect_value_types`).
    let value_types = collect_value_types(nir_func, &nir_func.name)?;

    // Pre-pass A: string literals become `.rodata` + `GlobalValue`s now,
    // while `&mut ctx.func` is still free (the builder will own it below).
    // Names embed the defining function, dst ValueId, and a counter so
    // two identical literals never collide. Step 2 scans EVERY block
    // (Step 1 only scanned the single entry block, since that was the
    // only block that could exist).
    let mut strings: HashMap<ValueId, (GlobalValue, i64)> = HashMap::new();
    let prefix = sanitize_symbol(&nir_func.name);
    let mut str_counter: u64 = 0;
    for block in &nir_func.blocks {
        for instr in &block.instrs {
            if let Instr::Const {
                dst,
                value: ConstValue::String(s),
                ..
            } = instr
            {
                let data_name = format!("noct_str_{}_{}_{}", prefix, dst, str_counter);
                str_counter += 1;
                let bytes = s.as_bytes().to_vec().into_boxed_slice();
                let data_id = obj_module
                    .declare_data(&data_name, Linkage::Local, false, false)
                    .map_err(|e| CompileError::Cranelift(e.to_string()))?;
                let mut desc = DataDescription::new();
                desc.define(bytes);
                obj_module
                    .define_data(data_id, &desc)
                    .map_err(|e| CompileError::Cranelift(e.to_string()))?;
                let gv = obj_module.declare_data_in_func(data_id, &mut ctx.func);
                strings.insert(*dst, (gv, s.len() as i64));
            }
        }
    }

    // `Unreachable`'s trap message is rodata too. Reserved unconditionally
    // (cheap) rather than conditionally scanning for whether this function
    // actually contains an Unreachable terminator first.
    let unreachable_msg = "unreachable code executed";
    let unreachable_data_name = format!("noct_str_{prefix}_unreachable_msg");
    let unreachable_data_id = obj_module
        .declare_data(&unreachable_data_name, Linkage::Local, false, false)
        .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    let mut unreachable_desc = DataDescription::new();
    unreachable_desc.define(unreachable_msg.as_bytes().to_vec().into_boxed_slice());
    obj_module
        .define_data(unreachable_data_id, &unreachable_desc)
        .map_err(|e| CompileError::Cranelift(e.to_string()))?;
    let unreachable_gv = obj_module.declare_data_in_func(unreachable_data_id, &mut ctx.func);

    // Pre-pass B: import every callee + runtime helper into this function.
    // (All-functions-into-all-functions also gives self-recursion for free.)
    let mut funcrefs: HashMap<NirFuncId, FuncRef> = HashMap::new();
    for (nir_id, clif_id) in clif_funcs.iter() {
        let fref = obj_module.declare_func_in_func(*clif_id, &mut ctx.func);
        funcrefs.insert(*nir_id, fref);
    }
    let rt = if let Some(rt_ids) = rt_ids {
        RtRefs {
            print: Some(obj_module.declare_func_in_func(rt_ids.print, &mut ctx.func)),
            arc_alloc: Some(obj_module.declare_func_in_func(rt_ids.arc_alloc, &mut ctx.func)),
            arc_retain: Some(obj_module.declare_func_in_func(rt_ids.arc_retain, &mut ctx.func)),
            arc_load: Some(obj_module.declare_func_in_func(rt_ids.arc_load, &mut ctx.func)),
            arc_release: Some(obj_module.declare_func_in_func(rt_ids.arc_release, &mut ctx.func)),
            static_load: Some(obj_module.declare_func_in_func(rt_ids.static_load, &mut ctx.func)),
            static_store: Some(obj_module.declare_func_in_func(rt_ids.static_store, &mut ctx.func)),
            panic: Some(obj_module.declare_func_in_func(rt_ids.panic, &mut ctx.func)),
            str_from_parts: Some(
                obj_module.declare_func_in_func(rt_ids.str_from_parts, &mut ctx.func),
            ),
            str_from_int: Some(obj_module.declare_func_in_func(rt_ids.str_from_int, &mut ctx.func)),
            str_from_float: Some(
                obj_module.declare_func_in_func(rt_ids.str_from_float, &mut ctx.func),
            ),
            str_from_bool: Some(
                obj_module.declare_func_in_func(rt_ids.str_from_bool, &mut ctx.func),
            ),
            str_from_char: Some(
                obj_module.declare_func_in_func(rt_ids.str_from_char, &mut ctx.func),
            ),
            str_concat: Some(obj_module.declare_func_in_func(rt_ids.str_concat, &mut ctx.func)),
            sleep_ms: Some(obj_module.declare_func_in_func(rt_ids.sleep_ms, &mut ctx.func)),
            exit: Some(obj_module.declare_func_in_func(rt_ids.exit, &mut ctx.func)),
            args: Some(obj_module.declare_func_in_func(rt_ids.args, &mut ctx.func)),
            fs_exists: Some(obj_module.declare_func_in_func(rt_ids.fs_exists, &mut ctx.func)),
            fs_read_bytes: Some(
                obj_module.declare_func_in_func(rt_ids.fs_read_bytes, &mut ctx.func),
            ),
            fs_write_bytes: Some(
                obj_module.declare_func_in_func(rt_ids.fs_write_bytes, &mut ctx.func),
            ),
            io_write: Some(obj_module.declare_func_in_func(rt_ids.io_write, &mut ctx.func)),
            io_writeln: Some(obj_module.declare_func_in_func(rt_ids.io_writeln, &mut ctx.func)),
            env_set: Some(obj_module.declare_func_in_func(rt_ids.env_set, &mut ctx.func)),
            log_emit: Some(obj_module.declare_func_in_func(rt_ids.log_emit, &mut ctx.func)),
            http_server_register: Some(
                obj_module.declare_func_in_func(rt_ids.http_server_register, &mut ctx.func),
            ),
            http_server_shutdown: Some(
                obj_module.declare_func_in_func(rt_ids.http_server_shutdown, &mut ctx.func),
            ),
            checked_sdiv: Some(obj_module.declare_func_in_func(rt_ids.checked_sdiv, &mut ctx.func)),
            checked_udiv: Some(obj_module.declare_func_in_func(rt_ids.checked_udiv, &mut ctx.func)),
            checked_srem: Some(obj_module.declare_func_in_func(rt_ids.checked_srem, &mut ctx.func)),
            checked_urem: Some(obj_module.declare_func_in_func(rt_ids.checked_urem, &mut ctx.func)),
            frem: Some(obj_module.declare_func_in_func(rt_ids.frem, &mut ctx.func)),
            alloc: Some(obj_module.declare_func_in_func(rt_ids.alloc, &mut ctx.func)),
            alloc_bytes: Some(obj_module.declare_func_in_func(rt_ids.alloc_bytes, &mut ctx.func)),
            realloc_bytes: Some(
                obj_module.declare_func_in_func(rt_ids.realloc_bytes, &mut ctx.func),
            ),
            free_bytes: Some(obj_module.declare_func_in_func(rt_ids.free_bytes, &mut ctx.func)),
            byte_buffer_op: Some(
                obj_module.declare_func_in_func(rt_ids.byte_buffer_op, &mut ctx.func),
            ),
            list_get: Some(obj_module.declare_func_in_func(rt_ids.list_get, &mut ctx.func)),
            string_char_at: Some(
                obj_module.declare_func_in_func(rt_ids.string_char_at, &mut ctx.func),
            ),
            list_append: Some(obj_module.declare_func_in_func(rt_ids.list_append, &mut ctx.func)),
            dashboard_echo: Some(
                obj_module.declare_func_in_func(rt_ids.dashboard_echo, &mut ctx.func),
            ),
            dashboard_arith: Some(
                obj_module.declare_func_in_func(rt_ids.dashboard_arith, &mut ctx.func),
            ),
        }
    } else {
        RtRefs::default()
    };

    {
        let mut builder = FunctionBuilder::new(&mut ctx.func, fb_ctx);

        // Declare every representable ValueId as a Cranelift `Variable`
        // up front (`declare_var` allocates the Variable — the driver maps
        // ids to builder-allocated vars, never the reverse). Sorted by id
        // so emitted IR is deterministic across builds. Aggregate-typed
        // ids are skipped, not guessed: any later touch panics honestly
        // (see `FuncLowerCtx::get`), and construction ops fail cleanly
        // first in practice.
        let mut sorted_ids: Vec<ValueId> = value_types.keys().copied().collect();
        sorted_ids.sort_by_key(|id| id.0);
        let mut vars: HashMap<ValueId, Variable> = HashMap::new();
        for id in sorted_ids {
            if let Some(ct) = clif_type_for_opt_with_pointer(&value_types[&id], pointer_type) {
                vars.insert(id, builder.declare_var(ct));
            }
        }

        // ---- one Cranelift block per NIR block ----
        let mut clif_blocks: HashMap<NirBlockId, ClifBlock> = HashMap::new();
        for block in &nir_func.blocks {
            clif_blocks.insert(block.id, builder.create_block());
        }

        // ---- collect leading Phis per non-entry block ----
        // NIR guarantees Phis are block-leading (NIR.md §4.1); scan from
        // the front and stop at the first non-Phi. The entry block has no
        // predecessors and therefore no real Phis — its parameters are the
        // function's own params, bound via
        // `append_block_params_for_function_params` below instead.
        // NOTE: no Cranelift block params are appended here. Merge values
        // flow through `Variable`s (edge copies at predecessors — see
        // `define_phi_edges`); the SSA builder infers the params itself.
        // Manually appending params here DOUBLE-handles every merge
        // (learned the hard way: leftover Step-1 code did exactly that,
        // and every function with a real Phi failed).
        let mut block_phis: HashMap<NirBlockId, Vec<(ValueId, Vec<(ValueId, NirBlockId)>)>> =
            HashMap::new();
        for block in &nir_func.blocks {
            if block.id == entry_nir_id {
                continue;
            }
            let mut phis = Vec::new();
            for instr in &block.instrs {
                match instr {
                    Instr::Phi { dst, incoming, .. } => {
                        phis.push((*dst, incoming.clone()));
                    }
                    _ => break,
                }
            }
            block_phis.insert(block.id, phis);
        }
        builder.append_block_params_for_function_params(clif_blocks[&entry_nir_id]);

        // Sealing happens AFTER all jumps are emitted (see below): every
        // `jump`/`brif` records the target as a predecessor internally
        // (`declare_block_predecessor`), which asserts the target is NOT
        // sealed yet. Sealing early — even though this lowerer uses no
        // `Variable`/`use_var` machinery and threads every Phi through
        // explicit block params by hand — panics the moment the first
        // jump is emitted. (Learned the hard way: an early-seal version
        // of this function failed every multi-block test plus every
        // straight-line test that shares this path.)
        let mut lower_ctx = FuncLowerCtx {
            funcrefs: &funcrefs,
            vars,
            strings,
            value_types: value_types.clone(),
            struct_fields,
            rt,
            pointer_type,
            ret_is_unit: matches!(nir_func.sig.ret.inner, Ty::Unit),
            is_entry,
        };

        // Bind the entry block's function-params by defining their slots
        // (params are just pre-defined variables — same `def_var` as every
        // other definition, no special binding map).
        builder.switch_to_block(clif_blocks[&entry_nir_id]);
        let entry_block_ref = nir_func.entry_block().expect("checked non-empty above");
        let clif_params = builder.block_params(clif_blocks[&entry_nir_id]).to_vec();
        for (i, (val_id, _ty)) in entry_block_ref.params.iter().enumerate() {
            let p = *clif_params
                .get(i)
                .ok_or_else(|| CompileError::MalformedFunction {
                    function: nir_func.name.clone(),
                    reason: format!(
                        "NIR declares {} params, Cranelift signature has {}",
                        entry_block_ref.params.len(),
                        clif_params.len()
                    ),
                })?;
            lower_ctx.set(&mut builder, *val_id, p);
        }

        // Lower every block in NIR order. This is a valid emission order
        // for if/while/for/int-match's shapes: `lowering.rs` never makes a
        // later block's Phi/value visible to an earlier one — every
        // cross-block reference is either a jump target (fine, blocks are
        // pre-created above) or a Phi `incoming` entry resolved at the
        // jump site (below), never a bare value read across blocks.
        for block in &nir_func.blocks {
            let clif_block = clif_blocks[&block.id];
            builder.switch_to_block(clif_block);

            // Bind this block's own Phi dsts to their Cranelift block
            // params (the entry block's "phis" are function params,
            // already bound above — skip it here).
            let phi_count = if block.id == entry_nir_id {
                0
            } else {
                // Leading Phis need no binding here: their dsts were
                // declared as `Variable`s up front, and each predecessor
                // defines them on the way in (see `define_phi_edges` at
                // the terminators below). `use_var` past the merge
                // resolves through the builder's inferred params. Just
                // count them so the loop below skips past them.
                block_phis.get(&block.id).map_or(0, |v| v.len())
            };

            // Lower non-Phi instructions (Phis were consumed above and
            // never reach `lower_instr`).
            for instr in block.instrs.iter().skip(phi_count) {
                debug_assert!(
                    !matches!(instr, Instr::Phi { .. }),
                    "non-leading Phi in block {} — violates NIR's block-leading-Phi guarantee (NIR.md §4.1)",
                    block.id.0
                );
                let handled = lower_instr(&mut builder, &mut lower_ctx, instr);
                if !handled {
                    return Err(CompileError::UnsupportedInstr {
                        function: nir_func.name.clone(),
                        instr: format!("{instr}"),
                        span: nir_func.span_for_instr(instr).cloned(),
                    });
                }
            }

            // Return and EarlyReturn share the function-return convention.
            // Branch/CondBranch/Unreachable are handled structurally below.
            // `Switch` is deliberately still rejected — nothing
            // in the frontend emits it today (NIR.md §4), and this backend
            // leaves it alone per the approved design.
            match &block.terminator {
                Some(term @ (Instr::Return { .. } | Instr::EarlyReturn { .. })) => {
                    let handled = lower_instr(&mut builder, &mut lower_ctx, term);
                    if !handled {
                        return Err(CompileError::UnsupportedInstr {
                            function: nir_func.name.clone(),
                            instr: format!("{term}"),
                            span: nir_func.span_for_instr(term).cloned(),
                        });
                    }
                }
                Some(Instr::Branch { target }) => {
                    // Edge copies first (defines the target's Phis from
                    // this path), then the bare jump — the builder fills
                    // the merge params itself.
                    define_phi_edges(
                        &mut builder,
                        &mut lower_ctx,
                        &block_phis,
                        *target,
                        block.id,
                        &nir_func.name,
                    )?;
                    builder.ins().jump(clif_blocks[target], &[]);
                }
                Some(Instr::CondBranch {
                    cond,
                    then_block,
                    else_block,
                }) => {
                    let cond_val = lower_ctx.get(&mut builder, *cond);
                    let cond_val = match lower_ctx.value_types.get(cond) {
                        Some(Ty::Option(_)) => {
                            let tag = builder.ins().load(
                                clif_types::I64,
                                MemFlagsData::new(),
                                cond_val,
                                0,
                            );
                            builder.ins().icmp_imm_s(IntCC::NotEqual, tag, 0)
                        }
                        Some(Ty::Result(_, _)) => {
                            let tag = builder.ins().load(
                                clif_types::I64,
                                MemFlagsData::new(),
                                cond_val,
                                0,
                            );
                            builder.ins().icmp_imm_s(IntCC::Equal, tag, 0)
                        }
                        _ => cond_val,
                    };
                    // Both edges' copies are emitted before the branch.
                    // Each incoming VALUE is read here, on the current
                    // path, before either successor runs — so every value
                    // placed is correct for its edge. The `def_var`s
                    // themselves do persist into both successors (Cranelift
                    // has no edge-scoped definitions), which is sound
                    // because a well-formed program never reads one edge's
                    // Phi dst on the other edge's path: such a read would
                    // be use-before-definition, which the frontend rejects
                    // (and which is stale-slot garbage in the VM too — a
                    // pre-existing frontend gap, not a backend one).
                    define_phi_edges(
                        &mut builder,
                        &mut lower_ctx,
                        &block_phis,
                        *then_block,
                        block.id,
                        &nir_func.name,
                    )?;
                    define_phi_edges(
                        &mut builder,
                        &mut lower_ctx,
                        &block_phis,
                        *else_block,
                        block.id,
                        &nir_func.name,
                    )?;
                    builder.ins().brif(
                        cond_val,
                        clif_blocks[then_block],
                        &[],
                        clif_blocks[else_block],
                        &[],
                    );
                }
                Some(Instr::Unreachable) => {
                    let ptr = builder.ins().symbol_value(clif_types::I64, unreachable_gv);
                    let len = builder
                        .ins()
                        .iconst(clif_types::I64, unreachable_msg.len() as i64);
                    let call_inst = builder.ins().call(
                        lower_ctx
                            .rt
                            .str_from_parts
                            .expect("unreachable uses the hosted runtime"),
                        &[ptr, len],
                    );
                    let msg = builder.inst_results(call_inst)[0];
                    // 1 == NOCTIVUE_TRAP_EXIT_CODE (all traps exit 1 per
                    // the non-negotiables). If runtime-native exports this
                    // as a named constant, wire it through abi.rs instead
                    // of this literal — verify before merging, don't let
                    // the two drift.
                    let exit_code = builder.ins().iconst(clif_types::I32, 1);
                    builder.ins().call(
                        lower_ctx
                            .rt
                            .panic
                            .expect("unreachable uses the hosted runtime"),
                        &[msg, exit_code],
                    );
                    // `noctivue_rt_panic` exits the process at runtime and
                    // never actually reaches here, but its Cranelift-level
                    // signature (abi.rs's RUNTIME_IMPORTS row) declares
                    // zero results with no diverging-call marker, so the
                    // verifier still requires a syntactically valid
                    // terminator after the call. This return is provably
                    // dead code; its value exists only to satisfy the
                    // verifier, matching the same defined-dummy idiom this
                    // file already uses for Unit-typed values elsewhere
                    // (see `Call`'s Unit-return arm in lower.rs).
                    if lower_ctx.is_entry {
                        let zero = builder.ins().iconst(clif_types::I64, 0);
                        builder.ins().return_(&[zero]);
                    } else if lower_ctx.ret_is_unit {
                        builder.ins().return_(&[]);
                    } else {
                        let dummy = match &nir_func.sig.ret.inner {
                            Ty::Float => builder.ins().f64const(0.0),
                            other => builder
                                .ins()
                                .iconst(clif_type_for_with_pointer(other, pointer_type), 0),
                        };
                        builder.ins().return_(&[dummy]);
                    }
                }
                Some(Instr::Switch { .. }) => {
                    return Err(CompileError::UnsupportedInstr {
                        function: nir_func.name.clone(),
                        instr: "switch".to_string(),
                        span: None,
                    });
                }
                Some(other) => {
                    return Err(CompileError::UnsupportedInstr {
                        function: nir_func.name.clone(),
                        instr: format!("{other}"),
                        span: nir_func.span_for_instr(other).cloned(),
                    });
                }
                None => {
                    return Err(CompileError::MalformedFunction {
                        function: nir_func.name.clone(),
                        reason: format!("block {} has no terminator", block.id.0),
                    });
                }
            }
        }

        // Every jump above has now declared its target's predecessors,
        // so every block can be sealed: no more predecessors will ever be
        // added. `finalize` requires this; sealing earlier breaks jump
        // emission (see the note where the seal loop used to live).
        for block in &nir_func.blocks {
            builder.seal_block(clif_blocks[&block.id]);
        }

        // 0.135's `finalize` takes the ISA's frontend config explicitly
        // (it used to be argument-free); `isa()` is still reachable through
        // the module after `ObjectBuilder::new` consumed the owned ISA.
        let frontend_config = obj_module.isa().frontend_config();
        builder.finalize(frontend_config);

        // Debug escape hatch: NOCTIVUE_DUMP_IR=1 prints each function's
        // Cranelift IR before define. Permanent, env-gated (zero cost
        // otherwise) — silent miscompiles are the backend's worst failure
        // mode and printf-debugging them through object bytes is hopeless.
        // (Placed after `finalize`, which consumes the builder and ends
        // its `&mut ctx.func` borrow — displaying earlier borrows `ctx`
        // while the builder still holds it.)
        if std::env::var("NOCTIVUE_DUMP_IR").as_deref() == Ok("1") {
            eprintln!("--- IR for `{}` ---\n{}", nir_func.name, ctx.func.display());
        }
    }

    obj_module.define_function(clif_id, &mut ctx).map_err(|e| {
        // The verifier/emit error alone ("Verifier errors") never says
        // WHAT failed — dump the function's IR with it. Error path only,
        // so no cost on success.
        CompileError::Cranelift(format!(
            "{e} (in function `{}`):\n{e:?}\n{}",
            nir_func.name,
            ctx.func.display()
        ))
    })?;

    Ok(())
}

/// Define each of `target`'s leading-Phi dsts from `from`'s incoming
/// values ("phi as parallel copies on the incoming edges"). Called at
/// every terminator that jumps into a block with Phis, BEFORE emitting
/// the jump itself — the definitions belong to the end of `from`, so the
/// merge block's later `use_var`s resolve through the builder's inferred
/// params. Jumps then carry no explicit arguments at all.
///
/// Missing incoming entry for `from` is NIR.md §4.1 item 10 malformed
/// CFG → hard error naming the edge, never a default (the native twin of
/// the VM's `MalformedCfg` trap on the same shape).
fn define_phi_edges(
    builder: &mut FunctionBuilder,
    ctx: &mut FuncLowerCtx,
    block_phis: &HashMap<NirBlockId, Vec<(ValueId, Vec<(ValueId, NirBlockId)>)>>,
    target: NirBlockId,
    from: NirBlockId,
    function: &str,
) -> Result<(), CompileError> {
    let phis = block_phis.get(&target).map(|v| v.as_slice()).unwrap_or(&[]);
    for (dst, incoming) in phis {
        let (val_id, _) = incoming.iter().find(|(_, b)| *b == from).ok_or_else(|| {
            CompileError::MalformedFunction {
                function: function.to_string(),
                reason: format!(
                    "block {} has a Phi ({}) with no incoming entry for predecessor {}",
                    target.0, dst, from.0
                ),
            }
        })?;
        let source_ty = ctx.value_types.get(val_id).cloned().ok_or_else(|| {
            CompileError::MalformedFunction {
                function: function.to_string(),
                reason: format!("Phi {dst} reads untyped value {val_id}"),
            }
        })?;
        let target_ty =
            ctx.value_types
                .get(dst)
                .cloned()
                .ok_or_else(|| CompileError::MalformedFunction {
                    function: function.to_string(),
                    reason: format!("Phi {dst} has no declared type"),
                })?;
        let source = ctx.get(builder, *val_id);
        let v = cast_value(builder, source, &source_ty, &target_ty, ctx.pointer_type).ok_or_else(
            || CompileError::MalformedFunction {
                function: function.to_string(),
                reason: format!(
                    "Phi {dst} cannot convert incoming value {val_id} from `{source_ty}` to `{target_ty}`"
                ),
            },
        )?;
        ctx.set(builder, *dst, v);
    }
    Ok(())
}
