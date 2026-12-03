//! NIR code-generation contract shared by native and future target backends.

use crate::hir::types::Ty;
use crate::nir::module::NirModule;
use std::fmt;

pub mod cranelift;
pub mod llvm;
pub mod planner;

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
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::Auto => "auto",
            BackendKind::Cranelift => "cranelift",
            BackendKind::Llvm => "llvm",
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
    ty.is_integer()
        || ty.is_float()
        || matches!(ty, Ty::Bool | Ty::Char)
        || (allow_unit && matches!(ty, Ty::Unit))
        || matches!(ty, Ty::Named(name, args) if name == "Ptr" && args.len() == 1)
}

pub fn compile(
    backend: BackendKind,
    module: &NirModule,
    options: &BackendOptions,
) -> Result<BackendArtifact, BackendError> {
    let target_triple = match &options.target {
        TargetSpec::Host => target_lexicon::HOST.to_string(),
        TargetSpec::Triple(triple) => triple.clone(),
    };
    if let Ok(triple) = target_triple.parse::<target_lexicon::Triple>() {
        let architecture = triple.architecture.to_string();
        let target_uses_64_bit_pointers = architecture.ends_with("64")
            || matches!(architecture.as_str(), "s390x" | "sparc64");
        let has_c_abi_pointer = module.functions.iter().any(|function| {
            (function.is_extern || function.is_exported)
                && (function
                    .sig
                    .params
                    .iter()
                    .any(|ty| is_c_abi_pointer(&ty.inner))
                    || is_c_abi_pointer(&function.sig.ret.inner))
        });
        if has_c_abi_pointer && !target_uses_64_bit_pointers {
            return Err(BackendError::new(
                "backend",
                format!(
                    "C ABI pointer signatures require a 64-bit target; `{}` is not supported",
                    triple
                ),
            ));
        }
    }

    let plan = planner::plan_backend(backend, module, options)?;
    match plan.backend {
        BackendKind::Auto => unreachable!("the planner always resolves Auto"),
        BackendKind::Cranelift => cranelift::driver::CraneliftBackend.compile(module, options),
        BackendKind::Llvm => llvm::LlvmBackend.compile(module, options),
    }
}

fn is_c_abi_pointer(ty: &Ty) -> bool {
    matches!(ty, Ty::Named(name, args) if name == "Ptr" && args.len() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nir::module::{NirFunction, NirModule};
    use crate::nir::types::{FuncSig, Mode as NirMode, NirTy};

    #[test]
    fn rejects_c_abi_pointer_signatures_on_32_bit_targets() {
        let mut module = NirModule::new();
        let mut function = NirFunction::new(
            module.new_func_id(),
            "pointer_export".to_string(),
            FuncSig::new(
                vec![NirTy::native(Ty::Named(
                    "Ptr".to_string(),
                    vec![Ty::Char],
                ))],
                NirTy::native(Ty::Unit),
                NirMode::Native,
            ),
            "pointer_export".to_string(),
            false,
        );
        function.is_exported = true;
        module.add_function(function);

        let error = compile(
            BackendKind::Cranelift,
            &module,
            &BackendOptions {
                target: TargetSpec::Triple("i686-unknown-linux-gnu".to_string()),
                ..BackendOptions::default()
            },
        )
        .expect_err("a 32-bit target cannot use the current 64-bit pointer ABI");
        assert!(error.message.contains("require a 64-bit target"));
    }
}
