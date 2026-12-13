# binary-writer

Binary Writer - Encode, decode, validate or transform binary writer data with streaming support, resource limits and compatibility tests.

Priority: **P2 - Post-launch / specialist**. Domain: Serialization, Schemas & Data Formats.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- BinaryWriter
- write_u8/u16/u32/u64
- write_i8/i16/i32/i64
- write_bytes
- write_string(text)
- position
- endian
- bytes()

## Dependencies

Build after: byte-order.

## Tests

    noct test
