# binary-reader

A byte cursor with an explicit byte order and bounds-checked integer, byte and
string reads, written in pure Noctivue.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import main` (or a module directly: `reader`,
`read`, `endian`).

### `reader` - the cursor

```nv
struct BinaryReader:
    bytes: [Int]
    position: Int
    endian: Endian
```

| Function | Signature | Notes |
| --- | --- | --- |
| `new` | `fn new(bytes: [Int]) -> BinaryReader` | Position 0, little-endian. |
| `new_with_endian` | `fn new_with_endian(bytes: [Int], order: Endian) -> BinaryReader` | |
| `position` | `fn position(cursor: BinaryReader) -> Int` | Next byte index. |
| `remaining` | `fn remaining(cursor: BinaryReader) -> Int` | Bytes left, never negative. |
| `is_eof` | `fn is_eof(cursor: BinaryReader) -> Bool` | |
| `set_endian` | `fn set_endian(cursor: BinaryReader, order: Endian) -> BinaryReader` | |
| `current_endian` | `fn current_endian(cursor: BinaryReader) -> Endian` | |
| `seek` | `fn seek(cursor: BinaryReader, target: Int) -> Result<BinaryReader, String>` | Rejects negative or past-the-end targets. |

### `read` - the reads

Because structs are passed by value, every read returns a step that carries
the payload **and the advanced reader**:

```nv
var cursor = reader::new(bytes)
let step = read::read_u16(cursor)
cursor = step.rest
```

| Function | Result |
| --- | --- |
| `read_u8/u16/u32/u64` | `Result<IntRead, String>` (`IntRead { value: Int, rest: BinaryReader }`) |
| `read_i8/i16/i32/i64` | `Result<IntRead, String>` |
| `read_bytes(count)` | `Result<BytesRead, String>` (`BytesRead { value: [Int], rest }`) |
| `read_string(length)` | `Result<StringRead, String>` (`StringRead { value: String, rest }`) |

Every read validates the whole range before touching it, so a failure never
advances the cursor. Errors name the byte offsets:

    read_u16: need 2 bytes at offset 5, buffer length 3
    read_bytes: count -1 is negative
    read_u32: byte at offset 2 is -1, expected 0..255

### `endian` - the byte order

| Function | Signature |
| --- | --- |
| `Endian` | `enum Endian: Little() Big()` - use the variants bare. |
| `endian_name` | `fn endian_name(value: Endian) -> String` |
| `endian_from_name` | `fn endian_from_name(name: String) -> Result<Endian, String>` |
| `native_endian` | `fn native_endian() -> Endian` |

`native_endian()` returns `Little`: every supported target is little-endian,
and the language cannot probe the host at runtime. Callers that care pass an
explicit `Endian`.

## Representation limits

- `Int` is **signed 64-bit**. `read_u64` covers `0..=9223372036854775807`;
  a value with the top bit set is an error with its byte offset, never a
  wrapped negative number. `read_i64` covers the full `Int` range, including
  `-9223372036854775808`.
- A byte is an `Int` in `0..=255`; any other element is rejected.
- `read_string` decodes **ASCII only**: the language has no code point to
  char conversion, so a byte above 127 is a named error with its offset,
  never a replacement char.
- No file descriptor or global state is involved: every read is a pure
  function of the reader value.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import read
import reader

match read::read_u16(reader::new([0xFE, 0xCA])):
    Ok(step): println("{step.value}")
    Err(e): println("bad record: {e}")
```

## Tests

    noct test

Five suites (`tests/*.nv`): the scaffold contract, the barrel surface, the
cursor, every read width and sign in both byte orders with each error form,
and local-encoder round trips for both endians (unsigned and signed,
including the `Int` boundaries).

## Dependencies

None beyond the language core.
