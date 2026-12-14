# binary-writer

An append-only byte buffer with an explicit byte order and range-checked
integer, byte and string writes, written in pure Noctivue.

Priority: **P2 - Post-launch / specialist**. Domain: Serialization, Schemas & Data Formats.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import main` (or a module directly: `writer`,
`write`, `endian`).

### `writer` - the buffer

```nv
struct BinaryWriter:
    bytes: [Int]
    endian: Endian
```

| Function | Signature | Notes |
| --- | --- | --- |
| `new` | `fn new() -> BinaryWriter` | Empty, little-endian. |
| `new_with_endian` | `fn new_with_endian(order: Endian) -> BinaryWriter` | |
| `position` | `fn position(cursor: BinaryWriter) -> Int` | Bytes written so far. |
| `bytes` | `fn bytes(cursor: BinaryWriter) -> [Int]` | The accumulated buffer. |
| `set_endian` | `fn set_endian(cursor: BinaryWriter, order: Endian) -> BinaryWriter` | Keeps written bytes. |
| `current_endian` | `fn current_endian(cursor: BinaryWriter) -> Endian` | |
| `clear` | `fn clear(cursor: BinaryWriter) -> BinaryWriter` | Empty buffer, same order. |

### `write` - the writes

Structs are passed by value, so every write returns the **advanced writer**:

```nv
var out = writer::new()
out = write::write_u16(out, 0x1234)?
```

| Function | Signature |
| --- | --- |
| `write_u8` | `fn write_u8(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_u16` | `fn write_u16(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_u32` | `fn write_u32(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_u64` | `fn write_u64(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_i8` | `fn write_i8(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_i16` | `fn write_i16(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_i32` | `fn write_i32(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_i64` | `fn write_i64(cursor: BinaryWriter, value: Int) -> Result<BinaryWriter, String>` |
| `write_bytes` | `fn write_bytes(cursor: BinaryWriter, values: [Int]) -> Result<BinaryWriter, String>` |
| `write_string` | `fn write_string(cursor: BinaryWriter, text: String) -> Result<BinaryWriter, String>` |

Nothing is truncated silently. Out-of-range values are errors:

    write_u8: value 256 is outside 0..255
    write_i8: value 128 is outside -128..127
    write_u64: value -1 is negative; Int cannot represent unsigned values above 9223372036854775807
    write_bytes: byte at offset 1 is 256, expected 0..255

### `endian` - the byte order

| Function | Signature |
| --- | --- |
| `Endian` | `enum Endian: Little() Big()` - use the variants bare. |
| `endian_name` | `fn endian_name(value: Endian) -> String` |
| `endian_from_name` | `fn endian_from_name(name: String) -> Result<Endian, String>` |
| `native_endian` | `fn native_endian() -> Endian` |

`native_endian()` returns `Little`: every supported target is little-endian,
and the language cannot probe the host at runtime.

## Representation limits

- `Int` is **signed 64-bit**. `write_u64` covers `0..=9223372036854775807`
  and rejects negative input; `write_i64` covers the full `Int` range by
  emitting the two's complement bytes.
- A byte is an `Int` in `0..=255`; anything else is rejected by
  `write_bytes`.
- `write_string` encodes **ASCII only**: the language has no code point to
  char conversion, so a char above U+007F cannot be turned into UTF-8 bytes.
  It is a named error with the char index, never a truncated byte.
- No file descriptor or global state is involved: every write is a pure
  function of the writer value.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import endian
import write
import writer

match write::write_u16(writer::new_with_endian(endian::Big), 0xCAFE):
    Ok(record): println("{record.bytes[0]}")
    Err(e): println("bad value: {e}")
```

## Tests

    noct test

Five suites (`tests/*.nv`): the scaffold contract, the barrel surface, the
writer state, every write width and sign in both byte orders with each error
form, and local-decoder round trips for both endians (unsigned and signed,
including the `Int` boundaries).

## Dependencies

None beyond the language core.
