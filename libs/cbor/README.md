# cbor

A CBOR codec (RFC 8949 subset) over the shared `data_model` value tree:
canonical-minimal encoding of integers, byte strings, ASCII text, arrays,
maps and the simple values `false`/`true`/`null`, plus a decoder that names
every rejected item and carries its byte offset.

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
| `encode_head` | `fn encode_head(major: Int, argument: Int) -> [Int]` | Shortest additional-information form. |
| `encode_int` | `fn encode_int(n: Int) -> [Int]` | Major 0 for `n >= 0`, major 1 for `n < 0`. |

Supported `Value` kinds: `Int` (canonical minimal encoding), `Text`
(major 3, ASCII only), `Bytes` (major 2, one `Int` per byte in `0..=255`),
`Array` (major 4, definite length), `Object` (major 5, definite length,
text keys) and `Bool`/`Null` (major 7, simple values 20/21/22). `Float` is
rejected with a named error.

### Decoding

| Function | Signature |
| --- | --- |
| `decode` | `fn decode(bytes: [Int]) -> Result<Value, DecodeError>` |
| `DecodeError` | `struct DecodeError { offset: Int, message: String }` |
| `cbor_error` | `fn cbor_error(offset: Int, message: String) -> DecodeError` |
| `describe` | `fn describe(error: DecodeError) -> String` |

Accepted: majors 0/1 (int), 2 (byte strings into `Bytes`), 3 (text into
`Text`), 4 (arrays), 5 (maps into `Object` with text keys) and major 7
simple values 20/21/22. Definite lengths only.

Rejected **by name**: indefinite lengths, tags, floats (`float16`,
`float32`, `float64`), `undefined`, other simple values, the break marker,
reserved additional information 28..30, a 64-bit argument above the signed
`Int` range, non-text map keys, non-ASCII text bytes, input bytes outside
`0..255`, truncated input and trailing bytes after the top-level item.

`offset` is a **0-based byte index**: the start of the offending item for
structural errors, the first missing index for truncation, and the
offending byte for text errors.

## Representation limits

- **`Int` is signed 64-bit.** CBOR can carry unsigned 64-bit arguments;
  one with the top bit set is a named decode error, never a wrapped
  negative number. Negative integers use major 1 (`-1 - n`), which covers
  the whole `Int` range including `-9223372036854775808`.
- **Text is ASCII only.** The language has no `Char -> Int` conversion and
  cannot construct a char above U+007F from a byte, so encoding a
  non-ASCII char and decoding a non-ASCII byte are named errors carrying
  their index/offset - never truncated or replaced data.
- **Maps are ordered lists.** A `Field` key is a `String`, so only text
  keys decode. Duplicate keys are preserved in document order (use
  `data_model::validate` to report them).
- **Definite lengths only.** Indefinite-length items are rejected by
  name, not silently concatenated.
- **Values are move-only.** Every operation consumes its argument.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import data_model::value
import decode
import encode

let bytes = encode::encode(value::text_value("hi"))
match decode::decode(bytes):
    Ok(decoded): println(value::kind_name(decoded))
    Err(e): println("bad cbor at {e.offset}: {e.message}")
```

## Tests

    noct test

Five suites (`tests/*.nv`): the package contract, exact encoder bytes for
every major and width boundary, RFC 8949 decoder vectors with every named
rejection and offset, structural round trips (including duplicate map keys
and the `Int` boundaries), and the barrel surface.

## Dependencies

`data_model = 0.0.1` - the shared `Value`/`Field` tree.
