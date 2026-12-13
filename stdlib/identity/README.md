# identity

Identity - Provide the identity primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Id<T>
- from_int / value
- next(source) explicit allocator
- is_valid
- equals
- key

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
