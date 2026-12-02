//! NIR code-generation contract shared by native and future target backends.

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

pub fn compile(
    backend: BackendKind,
    module: &NirModule,
    options: &BackendOptions,
) -> Result<BackendArtifact, BackendError> {
    let plan = planner::plan_backend(backend, module, options)?;
    match plan.backend {
        BackendKind::Auto => unreachable!("the planner always resolves Auto"),
        BackendKind::Cranelift => cranelift::driver::CraneliftBackend.compile(module, options),
        BackendKind::Llvm => llvm::LlvmBackend.compile(module, options),
    }
}
