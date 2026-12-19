//! noctivue-analyzer — Noctivue Language Server Protocol (LSP) server.
//!
//! Engine name: `noctivue-analyzer` (the rust-analyzer / tsserver equivalent
//! for Noctivue). Binary name: `noctivue-lsp` (kept for VS Code extension +
//! script compatibility).
//!
//! Module map (TOOLCHAIN_REBUILD_PLAN.md §4.6):
//! - [`server`] - `ServerState`, capabilities, dispatch, shutdown/exit and
//!   the concurrency/lock model.
//! - [`worker`] - shared document/workspace state and the per-request worker
//!   context (analysis off the message loop, cancellation, one response).
//! - [`documents`] - open documents, incremental text sync, analysis cache
//!   with per-document generations.
//! - [`workspace`] - workspace folders, settings, watched files, index.
//! - [`handlers`] - one module per feature group (nav, completion, symbols,
//!   editing, tokens, signatures), each `impl RequestContext`.
//! - [`convert`] - compiler-native values ↔ LSP types; [`text`] - UTF-16
//!   line indexing; [`nestpkg`] - nestpkg language servicing; [`store`] -
//!   content-store location.
//!
//! The LSP only adapts: lexing, parsing, resolution and type checking all
//! live in the compiler frontend.

mod convert;
mod documents;
mod handlers;
mod lint;
mod nestpkg;
mod server;
mod store;
mod text;
mod worker;
mod workspace;

use anyhow::Result;
use lsp_server::Connection;

fn main() -> Result<()> {
    let (connection, io_threads) = Connection::stdio();
    let mut server = server::ServerState::new(connection);
    let result = server.run();
    io_threads.join()?;
    result
}
