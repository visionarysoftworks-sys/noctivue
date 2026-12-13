# deferred-action

Deferred Action - Provide the deferred action primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Deferred
- push(action)
- run_all (LIFO)
- pending
- cancel
- is_empty

## Dependencies

Build after: scope-guard.

## Tests

    noct test
