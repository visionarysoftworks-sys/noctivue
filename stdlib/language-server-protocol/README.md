# language-server-protocol

Language Server Protocol - Provide language server protocol tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.

Priority: **P0 - Launch critical**. Domain: Developer Tools, Build & Package Ecosystem.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- JsonRpcRequest / JsonRpcResponse / JsonRpcError
- initialize / shutdown
- text_document_sync
- publish_diagnostics
- capabilities
- message framing

## Dependencies

Build after: json, source-span, diagnostic-engine.

## Tests

    noct test
