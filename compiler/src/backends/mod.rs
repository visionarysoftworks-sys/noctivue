//! NIR code-generation contract shared by native and future target backends.

use crate::nir::module::NirModule;
use std::fmt;

pub mod cranelift;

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
}

impl Default for BackendOptions {
    fn default() -> Self {
        Self {
            target: TargetSpec::Host,
            optimization: OptimizationLevel::Default,
        }
    }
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
    Cranelift,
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
    match backend {
        BackendKind::Cranelift => cranelift::driver::CraneliftBackend.compile(module, options),
    }
}
