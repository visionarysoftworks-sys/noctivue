# contracts

Contracts - Provide the contracts primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- require(condition, message)
- ensure(condition, message)
- invariant(condition, message)
- old(value) snapshot
- contract_violation details
- enable / disable

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
