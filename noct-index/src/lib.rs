//! Workspace symbol index for Noctivue.
//!
//! The index is built from per-file ASTs *before* the flat linker runs, so
//! every symbol keeps the identity of the file that declares it. Import edges
//! come from the real [`compiler::modules::ModuleGraph`] resolution rules, not
//! from a second guess at the module system.
//!
//! Typical use:
//!
//! ```
//! use noct_index::{Index, IndexOptions};
//!
//! # fn main() -> Result<(), String> {
//! let options = IndexOptions::default();
//! let (index, report) = Index::build(&options)?;
//! let _ = (index, report);
//! # Ok(())
//! # }
//! ```
//!
//! Everything is deterministic: files are ordered by path, and symbols by
//! path, then span.

mod discover;
mod index;
mod persist;
mod symbol;

pub use index::{BuildReport, FileEntry, ImportEdge, Index, IndexOptions};
pub use symbol::{Symbol, SymbolKind};
