# validation-core

Validation Core - Provide the validation core primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Validator<T>
- ValidationError { field, message }
- validate(value)
- collect (all errors, not first)
- combine(validators)
- map / and_then
- is_valid

## Dependencies

Build after: result, error-context.

## Tests

    noct test
