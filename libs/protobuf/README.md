# protobuf

A protobuf wire-format subset without a schema compiler: validated wire
types, tagged field records, varint and zigzag codecs with offsets,
length-delimited string fields, and message encode/decode over plain byte
lists.

Priority: **P2 - Post-launch / specialist**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `wire`,
`varint`, `zigzag`, `field`, `message`, `error`, `ascii`).

### `wire` - wire types

```nv
enum WireType:
    Varint()
    I64()
    Len()
    I32()
```

| Function | Signature | Notes |
| --- | --- | --- |
| `wire_type_code` | `fn wire_type_code(w: WireType) -> Int` | 0, 1, 2 or 5. |
| `wire_type_name` | `fn wire_type_name(w: WireType) -> String` | `varint`, `I64`, `len`, `I32`. |
| `wire_type_from_code` | `fn wire_type_from_code(code: Int) -> Result<WireType, String>` | Codes 3/4 (groups) and unknown codes are named errors. |

### `varint` - base-128 varints

| Function | Signature |
| --- | --- |
| `encode_varint` | `fn encode_varint(n: Int) -> [Int]` |
| `decode_varint` | `fn decode_varint(bytes: [Int], offset: Int) -> Result<VarintStep, Error>` |
| `VarintStep` | `struct VarintStep { value: Int, next: Int }` |

`Int` is signed 64-bit while a protobuf varint is unsigned 64-bit, so
`decode_varint` accepts only `0..=9223372036854775807`; a 10-byte value with
the top bit set is a named error, never a wrapped negative number.
`encode_varint` refuses negatives (panics): negative numbers are carried
through zigzag first.

### `zigzag` - signed numbers as varints

| Function | Signature |
| --- | --- |
| `zigzag_encode` | `fn zigzag_encode(n: Int) -> Result<Int, String>` |
| `zigzag_decode` | `fn zigzag_decode(encoded: Int) -> Result<Int, String>` |

The map is `0 -> 0`, `-1 -> 1`, `1 -> 2`, `-2 -> 3`, ... Because the encoded
value must fit in a signed `Int`, `zigzag_encode` covers about `+-2^62`
(`-4611686018427387904..=4611686018427387903`); outside it the error says the
doubled value would overflow. `zigzag_decode` is total over non-negative
inputs.

### `field` - tagged records

```nv
struct WireField:
    number: Int
    wire: WireType
    int_value: Int
    text_value: String
```

| Function | Signature | Notes |
| --- | --- | --- |
| `varint_field` | `fn varint_field(number: Int, n: Int) -> WireField` | |
| `string_field` | `fn string_field(number: Int, text: String) -> WireField` | |
| `i64_field` / `i32_field` | `fn i64_field(number: Int, n: Int) -> WireField` | Decode only. |
| `field_int` | `fn field_int(f: WireField) -> Result<Int, String>` | Varint/I64/I32 payload. |
| `field_text` | `fn field_text(f: WireField) -> Result<String, String>` | Len payload. |

The wire tag decides which payload slot is meaningful; the other slot keeps
a zero/empty default, and the accessors reject a mismatched tag.

> **Why `WireField`?** `data_model::value` already declares a `Field`, and
> this compiler conflates distinct structs that share a simple name in one
> compilation. The unique name keeps protobuf usable next to `data_model`.

### `message` - wire messages

| Function | Signature |
| --- | --- |
| `encode_field` | `fn encode_field(f: WireField) -> Result<[Int], String>` |
| `encode_message` | `fn encode_message(fields: [WireField]) -> Result<[Int], String>` |
| `decode_message` | `fn decode_message(bytes: [Int]) -> Result<[WireField], Error>` |
| `encode_string_field` | `fn encode_string_field(number: Int, text: String) -> Result<[Int], String>` |
| `decode_string_field` | `fn decode_string_field(f: WireField) -> Result<String, String>` |
| `check_field_number` | `fn check_field_number(number: Int) -> Result<Int, String>` |
| `max_field_number` | `fn max_field_number() -> Int` |

`encode_field` accepts field numbers `1..=536870911` (`2^29 - 1`) and wire
types `varint` (0) and `len` (2) only. `decode_message` reads every field in
the body: varint and len payloads land in their tagged slot, I64 and I32
payloads decode into `int_value` as little-endian two's complement
(re-encoding those two is not supported), and the deprecated group codes
plus unknown codes are rejected by name.

### `error` - decode errors

| Function | Signature |
| --- | --- |
| `Error` | `struct Error { offset: Int, message: String }` |
| `wire_error` | `fn wire_error(offset: Int, message: String) -> Error` |
| `describe` | `fn describe(error: Error) -> String` |

`offset` is a 0-based byte index: the start of the offending field for
structural errors, the first missing index for truncation, and the
offending byte for string errors.

## Representation limits

- **Signed 64-bit.** `Int` cannot hold the upper half of the unsigned 64-bit
  varint range; such values are named errors. Negative field values are only
  representable through zigzag (about `+-2^62`).
- **String fields are ASCII only.** The language has no `Char -> Int`
  conversion and cannot construct a char above U+007F from a byte, so a
  non-ASCII char or byte is a named error carrying its index/offset.
- **No schema compiler.** Messages are lists of tagged fields; the caller
  owns the schema and the field semantics.
- **Values are move-only.** Every operation consumes its argument.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import field
import message

let version = field::varint_field(1, 150)
let name = field::string_field(2, "testing")
match message::encode_message([version, name]):
    Ok(bytes):
        match message::decode_message(bytes):
            Ok(fields): println("decoded {fields.length} fields")
            Err(e): println("bad protobuf at {e.offset}: {e.message}")
    Err(e): println("cannot encode: {e}")
```

## Tests

    noct test

Eight suites (`tests/*.nv`): the package contract, wire type validation,
varint exact bytes with truncation and over-long rejection, zigzag range and
inversion, field tagging and accessors, message vectors with every named
decode error and offset, round trips (including zigzag negatives), and the
barrel surface.

## Dependencies

`data_model = 0.0.1` - the package identity shares the family value tree,
though the wire subset itself works on `[Int]`.
