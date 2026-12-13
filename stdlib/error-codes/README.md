# error-codes

Error Codes - Provide the error codes primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- ErrorCode
- parse / format
- domain_of (language, runtime, package, user)
- is_valid
- range constants
- next_in_domain

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
