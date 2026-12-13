# stable-hash

Stable Hash - Provide the stable hash primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- hash_bytes / hash_string / hash_int
- combine(a, b)
- to_hex
- equals(a, b)
- empty_hash
- documented algorithm id

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
