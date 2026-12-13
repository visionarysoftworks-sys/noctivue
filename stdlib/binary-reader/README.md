# binary-reader

Binary Reader - Encode, decode, validate or transform binary reader data with streaming support, resource limits and compatibility tests.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- BinaryReader
- read_u8/u16/u32/u64
- read_i8/i16/i32/i64
- read_bytes(count)
- read_string(length)
- position / remaining
- endian
- bounds errors

## Dependencies

Build after: byte-order.

## Tests

    noct test
