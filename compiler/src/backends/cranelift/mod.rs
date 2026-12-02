//! Cranelift implementation of the shared NIR code-generation contract.
//!
//! The driver owns object emission, `lower` handles instruction lowering,
//! and `abi` defines the extern-"C" runtime boundary.

pub mod abi;
pub mod driver;
pub mod lower;
