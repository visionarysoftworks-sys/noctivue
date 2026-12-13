# error-context

Error Context - Attach structured context and causal information to failures.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- ErrorContext
- message / code / span / cause
- with_context
- metadata(key, value)
- chain_length
- render

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
