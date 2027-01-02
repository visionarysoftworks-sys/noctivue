//! NIR code-generation contract shared by native and future target backends.

use crate::hir::types::Ty;
use crate::nir::instr::Instr;
use crate::nir::module::NirModule;
use std::fmt;

pub mod cranelift;
pub mod llvm;
pub mod planner;
pub mod wasm;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TargetSpec {
    Host,
    Triple(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptimizationLevel {
    Default,
    None,
    Speed,
    SpeedAndSize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendOptions {
    pub target: TargetSpec,
    pub optimization: OptimizationLevel,
    pub intent: CompilationIntent,
}

impl Default for BackendOptions {
    fn default() -> Self {
        Self {
            target: TargetSpec::Host,
            optimization: OptimizationLevel::Default,
            intent: CompilationIntent::Development,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompilationIntent {
    Development,
    ShortLived,
    PerformanceCritical,
    ComputeIntensive,
    Production,
    LowLatency,
    BenchmarkSelected,
    ProfileGuided,
    Jit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactFormat {
    NativeObject,
    WasmModule,
}

#[derive(Debug)]
pub struct BackendArtifact {
    pub format: ArtifactFormat,
    pub target: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct BackendError {
    pub backend: &'static str,
    pub message: String,
    pub span: Option<crate::diagnostics::Span>,
}

impl BackendError {
    pub fn new(backend: &'static str, message: impl Into<String>) -> Self {
        Self {
            backend,
            message: message.into(),
            span: None,
        }
    }

    pub fn with_span(mut self, span: Option<crate::diagnostics::Span>) -> Self {
        if self.span.is_none() {
            self.span = span;
        }
        self
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} backend: {}", self.backend, self.message)?;
        if let Some(span) = &self.span {
            write!(f, " (source bytes {}..{})", span.start, span.end)?;
        }
        Ok(())
    }
}

impl std::error::Error for BackendError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendKind {
    Auto,
    Cranelift,
    Llvm,
    Wasm,
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::Auto => "auto",
            BackendKind::Cranelift => "cranelift",
            BackendKind::Llvm => "llvm",
            BackendKind::Wasm => "wasm",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendPlan {
    pub backend: BackendKind,
    pub reason: String,
}

pub trait CodegenBackend {
    fn compile(
        &self,
        module: &NirModule,
        options: &BackendOptions,
    ) -> Result<BackendArtifact, BackendError>;
}

#[cfg(test)]
mod lowering_tests {
    use super::*;
    use crate::hir::types::Ty;
    use crate::nir::instr::{BitwiseOp, ConstValue, Instr};
    use crate::nir::module::{Block, NirFunction, NirModule};
    use crate::nir::types::{BlockId, FuncSig, Mode, NirTy, ValueId};

    fn cast_fixture() -> NirModule {
        let mut module = NirModule::new();
        let id = module.new_func_id();
        let sig = FuncSig::new(Vec::new(), NirTy::native(Ty::Unit), Mode::Native);
        let mut function = NirFunction::new(id, "main".to_string(), sig, "main".to_string(), false);
        let mut block = Block::new(BlockId(0));
        block.add_instr(Instr::Const {
            dst: ValueId(0),
            value: ConstValue::Int(255),
            ty: NirTy::native(Ty::Int8),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(1),
            src: ValueId(0),
            from_ty: NirTy::native(Ty::Int8),
            to_ty: NirTy::native(Ty::Int),
        });
        block.add_instr(Instr::Const {
            dst: ValueId(2),
            value: ConstValue::Float(1.5),
            ty: NirTy::native(Ty::Float32),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(3),
            src: ValueId(2),
            from_ty: NirTy::native(Ty::Float32),
            to_ty: NirTy::native(Ty::Float),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(4),
            src: ValueId(0),
            from_ty: NirTy::native(Ty::Int8),
            to_ty: NirTy::native(Ty::Float),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(5),
            src: ValueId(2),
            from_ty: NirTy::native(Ty::Float32),
            to_ty: NirTy::native(Ty::UInt32),
        });
        block.add_instr(Instr::BitNot {
            dst: ValueId(6),
            src: ValueId(0),
            ty: NirTy::native(Ty::Int8),
        });
        for (index, op) in [
            BitwiseOp::And,
            BitwiseOp::Or,
            BitwiseOp::Xor,
            BitwiseOp::Shl,
            BitwiseOp::Shr,
        ]
        .into_iter()
        .enumerate()
        {
            block.add_instr(Instr::Bitwise {
                dst: ValueId(7 + index as u32),
                op,
                lhs: ValueId(0),
                rhs: ValueId(0),
                ty: NirTy::native(Ty::Int8),
            });
        }
        block.add_instr(Instr::Const {
            dst: ValueId(12),
            value: ConstValue::Int(255),
            ty: NirTy::native(Ty::UInt8),
        });
        block.add_instr(Instr::Bitwise {
            dst: ValueId(13),
            op: BitwiseOp::Shr,
            lhs: ValueId(12),
            rhs: ValueId(12),
            ty: NirTy::native(Ty::UInt8),
        });
        block.add_instr(Instr::Const {
            dst: ValueId(14),
            value: ConstValue::Char('A'),
            ty: NirTy::native(Ty::Char),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(15),
            src: ValueId(14),
            from_ty: NirTy::native(Ty::Char),
            to_ty: NirTy::native(Ty::Int),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(16),
            src: ValueId(1),
            from_ty: NirTy::native(Ty::Int),
            to_ty: NirTy::native(Ty::Char),
        });
        block.set_terminator(Instr::Return { val: None });
        function.add_block(block);
        module.func_by_name.insert("main".to_string(), id);
        module.functions.push(function);
        module
    }

    fn pointer_cast_fixture() -> NirModule {
        let mut module = NirModule::new();
        let id = module.new_func_id();
        let sig = FuncSig::new(Vec::new(), NirTy::native(Ty::Unit), Mode::Native);
        let mut function = NirFunction::new(id, "main".to_string(), sig, "main".to_string(), false);
        let pointer = Ty::Pointer(Box::new(Ty::Int), false);
        let mut block = Block::new(BlockId(0));
        block.add_instr(Instr::Const {
            dst: ValueId(0),
            value: ConstValue::Null,
            ty: NirTy::native(pointer.clone()),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(1),
            src: ValueId(0),
            from_ty: NirTy::native(pointer.clone()),
            to_ty: NirTy::native(Ty::Int),
        });
        block.add_instr(Instr::Cast {
            dst: ValueId(2),
            src: ValueId(1),
            from_ty: NirTy::native(Ty::Int),
            to_ty: NirTy::native(pointer),
        });
        block.set_terminator(Instr::Return { val: None });
        function.add_block(block);
        module.func_by_name.insert("main".to_string(), id);
        module.functions.push(function);
        module
    }

    #[test]
    fn integer_and_float_casts_lower_for_native_and_wasm_targets() {
        let module = cast_fixture();
        let options = BackendOptions::default();

        let llvm_ir = llvm::emit_llvm_ir(&module, &options).expect("emit LLVM IR");
        assert!(llvm_ir.contains("sext i8"));
        assert!(llvm_ir.contains("fpext float"));
        assert!(llvm_ir.contains("sitofp i8"));
        assert!(llvm_ir.contains("fptoui float"));
        assert!(llvm_ir.contains("zext i32"));
        assert!(llvm_ir.contains("trunc i64"));
        assert!(llvm_ir.contains("xor i8"));
        assert!(llvm_ir.contains(" and i8 "));
        assert!(llvm_ir.contains(" or i8 "));
        assert!(llvm_ir.contains(" xor i8 "));
        assert!(llvm_ir.contains(" shl i8 "));
        assert!(llvm_ir.contains(" ashr i8 "));
        assert!(llvm_ir.contains(" lshr i8 "));

        cranelift::driver::CraneliftBackend
            .compile(&module, &options)
            .expect("compile Cranelift casts");
        let wasm = wasm::WasmBackend
            .compile(&module, &options)
            .expect("compile WASM casts");
        assert!(!wasm.bytes.is_empty());
    }

    #[test]
    fn pointer_integer_casts_lower_for_native_backends() {
        let module = pointer_cast_fixture();
        let options = BackendOptions::default();
        let llvm_ir = llvm::emit_llvm_ir(&module, &options).expect("emit pointer-cast LLVM IR");
        assert!(llvm_ir.contains("ptrtoint ptr"));
        assert!(llvm_ir.contains("inttoptr i64"));
        cranelift::driver::CraneliftBackend
            .compile(&module, &options)
            .expect("compile Cranelift pointer casts");
    }
}

pub(crate) fn is_c_abi_type(ty: &Ty, allow_unit: bool) -> bool {
    match ty {
        ty if ty.is_integer() || ty.is_float() => true,
        Ty::Bool | Ty::Char => true,
        Ty::Unit => allow_unit,
        Ty::Named(name, args) if name == "Ptr" => args.len() == 1,
        Ty::Named(name, args) if name == "CFunction" && args.len() == 1 => {
            matches!(&args[0], Ty::Fn(params, ret)
                if params.iter().all(|param| is_c_abi_type(param, false))
                    && is_c_abi_type(ret, true))
        }
        _ => false,
    }
}

pub(crate) fn is_c_abi_import_type(ty: &Ty, allow_unit: bool) -> bool {
    matches!(ty, Ty::String) || is_c_abi_type(ty, allow_unit)
}

pub(crate) fn target_pointer_width(options: &BackendOptions) -> Result<u8, BackendError> {
    let target_triple = match &options.target {
        TargetSpec::Host => target_lexicon::HOST.to_string(),
        TargetSpec::Triple(triple) => triple.clone(),
    };
    let triple = target_triple
        .parse::<target_lexicon::Triple>()
        .map_err(|error| {
            BackendError::new(
                "backend",
                format!("invalid target triple `{target_triple}`: {error}"),
            )
        })?;
    let width = triple.pointer_width().map_err(|_| {
        BackendError::new(
            "backend",
            format!("target `{triple}` does not have a supported pointer width"),
        )
    })?;
    let bits = width.bits();
    if !matches!(bits, 32 | 64) {
        return Err(BackendError::new(
            "backend",
            format!("C ABI pointers require a 32-bit or 64-bit target; `{triple}` uses {bits}-bit pointers"),
        ));
    }
    Ok(bits)
}

pub fn compile(
    backend: BackendKind,
    module: &NirModule,
    options: &BackendOptions,
) -> Result<BackendArtifact, BackendError> {
    crate::nir::verify::verify_module(module).map_err(|error| {
        let span = module
            .functions
            .iter()
            .find(|function| error.contains(&format!("function `{}`", function.name)))
            .or_else(|| module.functions.first())
            .and_then(|function| function.first_source_span().cloned());
        BackendError::new("nir", error).with_span(span)
    })?;
    if backend != BackendKind::Wasm {
        for function in &module.functions {
            for instr in function
                .blocks
                .iter()
                .flat_map(|block| block.instrs.iter().chain(block.terminator.iter()))
            {
                let unresolved = match instr {
                    Instr::Call { func, .. }
                    | Instr::FuncRef { func, .. }
                    | Instr::ClosureNew { func, .. } => {
                        module.get_function_by_id(*func).is_none().then_some(*func)
                    }
                    _ => None,
                };
                if let Some(func) = unresolved {
                    return Err(BackendError::new(
                        backend.as_str(),
                        format!(
                            "unresolved callee {func} in function `{}`; no native function reference can be created",
                            function.name
                        ),
                    )
                    .with_span(function.span_for_instr(instr).cloned()));
                }
            }
        }
    }
    let has_c_abi_pointer = module.functions.iter().any(|function| {
        (function.is_extern || function.is_exported)
            && (function
                .sig
                .params
                .iter()
                .any(|ty| is_c_abi_pointer(&ty.inner))
                || is_c_abi_pointer(&function.sig.ret.inner))
    });
    if has_c_abi_pointer {
        target_pointer_width(options)?;
    }

    let plan = planner::plan_backend(backend, module, options).map_err(|error| {
        if error.span.is_some() || !error.message.contains("backend supports") {
            return error;
        }
        error.with_span(
            module
                .functions
                .iter()
                .find_map(|function| function.first_source_span().cloned()),
        )
    })?;
    match plan.backend {
        BackendKind::Auto => unreachable!("the planner always resolves Auto"),
        BackendKind::Cranelift => cranelift::driver::CraneliftBackend.compile(module, options),
        BackendKind::Llvm => llvm::LlvmBackend.compile(module, options),
        BackendKind::Wasm => wasm::WasmBackend.compile(module, options),
    }
}

fn is_c_abi_pointer(ty: &Ty) -> bool {
    matches!(ty, Ty::Named(name, args) if name == "Ptr" && args.len() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nir::instr::Instr;
    use crate::nir::module::{Block, NirFunction, NirModule};
    use crate::nir::types::ValueId;
    use crate::nir::types::{FuncSig, Mode as NirMode, NirTy};

    #[test]
    fn resolves_abi_pointer_width_from_target_triple() {
        assert_eq!(
            target_pointer_width(&BackendOptions {
                target: TargetSpec::Triple("i686-unknown-linux-gnu".to_string()),
                ..BackendOptions::default()
            })
            .expect("32-bit target has a supported pointer width"),
            32
        );
        assert_eq!(
            target_pointer_width(&BackendOptions {
                target: TargetSpec::Triple("x86_64-unknown-linux-gnu".to_string()),
                ..BackendOptions::default()
            })
            .expect("64-bit target has a supported pointer width"),
            64
        );
    }

    #[test]
    fn malformed_nir_errors_keep_a_source_location() {
        let mut module = NirModule::new();
        let id = module.new_func_id();
        let sig = crate::nir::types::FuncSig::new(
            Vec::new(),
            crate::nir::types::NirTy::native(Ty::Unit),
            crate::nir::types::Mode::Native,
        );
        let mut function =
            crate::nir::module::NirFunction::new(id, "main".into(), sig, "main".into(), false);
        function
            .source_spans
            .insert(ValueId(0), crate::diagnostics::Span { start: 11, end: 14 });
        module.functions.push(function);

        let error = compile(BackendKind::Cranelift, &module, &BackendOptions::default())
            .expect_err("a function without blocks is malformed NIR");
        assert_eq!(error.backend, "nir");
        assert_eq!(
            error.span,
            Some(crate::diagnostics::Span { start: 11, end: 14 })
        );
    }

    #[test]
    fn rejects_unsupported_16_bit_c_abi_pointer_targets() {
        let mut module = NirModule::new();
        let mut function = NirFunction::new(
            module.new_func_id(),
            "pointer_export".to_string(),
            FuncSig::new(
                vec![NirTy::native(Ty::Named("Ptr".to_string(), vec![Ty::Char]))],
                NirTy::native(Ty::Unit),
                NirMode::Native,
            ),
            "pointer_export".to_string(),
            false,
        );
        function.is_exported = true;
        let mut entry = Block::new(module.new_block_id());
        entry.params.push((
            ValueId(0),
            NirTy::native(Ty::Named("Ptr".to_string(), vec![Ty::Char])),
        ));
        entry.set_terminator(Instr::Return { val: None });
        function.blocks.push(entry);
        module.add_function(function);

        let error = compile(
            BackendKind::Cranelift,
            &module,
            &BackendOptions {
                target: TargetSpec::Triple("avr-unknown-unknown".to_string()),
                ..BackendOptions::default()
            },
        )
        .expect_err("16-bit targets cannot use the C pointer ABI");
        assert!(error.message.contains("32-bit or 64-bit target"));
    }
}
