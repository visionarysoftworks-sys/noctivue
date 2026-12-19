//! Feature handlers, one module per LSP feature group.
//!
//! Each module implements `ServerState` methods for its requests; the
//! dispatch table in `server.rs` names them. Boundary rule: handlers own
//! feature logic and response shaping, while document state stays in
//! `documents`, workspace state in `workspace`, and protocol value conversion
//! in `convert`.

pub(crate) mod ast_util;
pub(crate) mod completion;
pub(crate) mod diagnostics;
pub(crate) mod editing;
pub(crate) mod nav;
pub(crate) mod signatures;
pub(crate) mod structure;
pub(crate) mod symbols;
pub(crate) mod tokens;
