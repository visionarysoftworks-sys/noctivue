# byte-order

Byte Order - Provide the byte order primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Endian (little, big)
- native_endian()
- read_u16/u32/u64(bytes, offset, endian)
- write_u16/u32/u64(value, endian)
- read_i32 / write_i32
- swap16/32/64
- bounds errors

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
