# assertions

Assertions - Provide the assertions primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- assert_true / assert_false
- assert_eq / assert_ne
- assert_some / assert_none
- assert_ok / assert_err
- fail(message)
- assert_contains
- assert_in_range

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
