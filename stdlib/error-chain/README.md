# error-chain

Error Chain - Preserve nested causes while rendering concise user-facing errors.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- ErrorChain
- push / pop
- root_cause
- length / is_empty
- contexts
- render

## Dependencies

Build after: error-context.

## Tests

    noct test
