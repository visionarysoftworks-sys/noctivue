//! NIR code-generation contract shared by native and future target backends.

use crate::hir::types::Ty;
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
}

impl BackendError {
    pub fn new(backend: &'static str, message: impl Into<String>) -> Self {
        Self {
            backend,
            message: message.into(),
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} backend: {}", self.backend, self.message)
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
    crate::nir::verify::verify_module(module).map_err(|error| BackendError::new("nir", error))?;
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

    let plan = planner::plan_backend(backend, module, options)?;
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
