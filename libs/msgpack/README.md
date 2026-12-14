# msgpack

A MessagePack codec subset over the shared `data_model` value tree:
shortest-form integers, ASCII strings, arrays and maps, plus a decoder that
names every rejected marker and carries its byte offset.

Priority: **P2 - Post-launch / specialist**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `encode`,
`decode`, `decode_error`, `ascii`).

### Encoding

| Function | Signature | Notes |
| --- | --- | --- |
| `encode` | `fn encode(v: Value) -> [Int]` | Panics with the named message from `try_encode` when the value is outside the subset. |
| `try_encode` | `fn try_encode(v: Value) -> Result<[Int], String>` | Every rejection is a named error. |
| `encode_int` | `fn encode_int(n: Int) -> [Int]` | Shortest signed form. |
| `encode_text` | `fn encode_text(s: String) -> Result<[Int], String>` | ASCII only. |

Emittable families: nil, false/true; positive fixint and uint8/16/32/64;
negative fixint and int8/16/32/64; fixstr/str8/str16/str32; fixarray,
array16/32; fixmap, map16/32 with text keys. `Float` and `Bytes` are named
errors - the subset has no float or bin family.

### Decoding

| Function | Signature |
| --- | --- |
| `decode` | `fn decode(bytes: [Int]) -> Result<Value, DecodeError>` |
| `DecodeError` | `struct DecodeError { offset: Int, message: String }` |
| `msgpack_error` | `fn msgpack_error(offset: Int, message: String) -> DecodeError` |
| `describe` | `fn describe(error: DecodeError) -> String` |

All of the above families decode; the int families accept every definite
width. Rejected **by name**: bin8/16/32, ext8/16/32 and fixext1..16,
float32/float64, the reserved marker `0xc1`, non-text map keys, non-ASCII
string bytes, input bytes outside `0..255`, truncated input and trailing
bytes after the top-level item.

`offset` is a **0-based byte index**: the start of the offending item for
structural errors, the first missing index for truncation, and the
offending byte for string errors.

## Representation limits

- **`Int` is signed 64-bit.** uint64 values with the top bit set are a named
  decode error, never a wrapped negative number. Every signed width is
  supported, including `-9223372036854775808` (int64 is assembled from a
  signed top byte plus a 56-bit magnitude, so no intermediate overflows).
- **Text is ASCII only.** The language has no `Char -> Int` conversion and
  cannot construct a char above U+007F from a byte, so encoding a
  non-ASCII char and decoding a non-ASCII byte are named errors carrying
  their index/offset - never truncated or replaced data.
- **No bin or ext family.** `Bytes` cannot be represented in this subset;
  use `cbor` for byte payloads.
- **Maps are ordered lists.** A `Field` key is a `String`, so only text
  keys decode. Duplicate keys are preserved in document order.
- **Values are move-only.** Every operation consumes its argument.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import data_model::value
import decode
import encode

let bytes = encode::encode(value::int_value(200))
match decode::decode(bytes):
    Ok(decoded): println(value::kind_name(decoded))
    Err(e): println("bad msgpack at {e.offset}: {e.message}")
```

## Tests

    noct test

Five suites (`tests/*.nv`): the package contract, exact encoder bytes for
every family boundary, decoder vectors for every family with each named
rejection and offset, structural round trips (including duplicate map keys
and the `Int` boundaries), and the barrel surface.

## Dependencies

`data_model = 0.0.1` - the shared `Value`/`Field` tree.
