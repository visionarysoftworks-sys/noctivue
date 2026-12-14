# json

A JSON tree, parser, renderer and accessors, written in pure Noctivue.
No builtin JSON support is used: the whole codec is in `lib/`.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import main` (or a module directly: `value`,
`parser`, `parse_error`, `pretty`, `query`, `pointer`, `ops`, `canonical`,
`codec`, `limits`, `stream`).

### `Value` - the tree

```nv
enum Value:
    Null()
    Bool(Bool)
    Number(Int)
    String(String)
    Array([Value])
    Object([Field])

struct Field:
    key: String
    value: Value
```

The language has no map type, so **an object is an ordered list of
`Field { key, value }`**. The parser keeps document order and rejects
duplicate keys; `stringify` re-renders that order, so a parsed document
round-trips. Unit variants are declared `Null()` and used bare (`Null`).

Values are move-only (as all enums are), so every operation consumes its
input. Re-parse or rebuild when you need the same tree twice.

### Constructors

| Function | Signature |
| --- | --- |
| `null_value` | `fn null_value() -> Value` |
| `bool_value` | `fn bool_value(b: Bool) -> Value` |
| `number_value` | `fn number_value(n: Int) -> Value` |
| `string_value` | `fn string_value(s: String) -> Value` |
| `array` | `fn array(items: [Value]) -> Value` |
| `object` | `fn object(fields: [Field]) -> Value` |
| `field` | `fn field(key: String, value: Value) -> Field` |

### Parsing

| Function | Signature |
| --- | --- |
| `parse` | `fn parse(text: String) -> Result<Value, ParseError>` |
| `ParseError` | `struct ParseError { offset: Int, message: String }` |
| `parse_error` | `fn parse_error(offset: Int, message: String) -> ParseError` |
| `describe` | `fn describe(error: ParseError) -> String` |

Accepted: `null`, `true`, `false`, integers, strings, arrays, objects and
JSON whitespace. Rejected with an offset: trailing garbage, duplicate object
keys, leading zeros, fractions and exponents (`1.5`, `1e3`), out-of-range
numbers, unterminated strings/arrays/objects, bad escapes and missing
separators.

`offset` is a **character offset** into the input (0-based), because
`text[i]` indexes chars. For ASCII documents char and byte offsets agree.

### Rendering and inspection

| Function | Signature | Notes |
| --- | --- | --- |
| `stringify` | `fn stringify(value: Value) -> String` | Compact JSON; inverse of `parse` for parsed values. |
| `get` | `fn get(value: Value, key: String) -> Option<Value>` | First matching object field. |
| `index` | `fn index(value: Value, i: Int) -> Option<Value>` | Array element, bounds-checked. |
| `validate` | `fn validate(value: Value) -> [String]` | Every structural problem, `$.a[0].b` paths. |
| `equals` | `fn equals(a: Value, b: Value) -> Bool` | Arrays element-wise, objects in document order. |
| `kind_name` | `fn kind_name(value: Value) -> String` | `null`, `bool`, `number`, `string`, `array`, `object`. |

`stringify` escapes `"`, `\`, newline, carriage return, tab and the remaining
ASCII controls (`\u00XX`); non-ASCII text passes through unchanged.

## Foundation modules

`main` re-exports every module below, and every one is self-contained: no
other stdlib package is imported. All values are move-only, so every
function consumes its inputs and returns fresh data.

### `pretty` - multi-line rendering

| Function | Signature |
| --- | --- |
| `stringify_pretty` | `fn stringify_pretty(value: Value, indent: Int) -> Result<String, String>` |
| `roundtrip` | `fn roundtrip(value: Value, indent: Int) -> Result<String, String>` |
| `max_indent` | `fn max_indent() -> Int` |

`indent` is spaces per nesting level, `0..=8` (8 is `max_indent`); anything
else is an `Err` naming the range. Arrays and objects put one element per
line with a trailing comma on all but the last; empty containers stay
`[]` / `{}`; scalars, including string escaping, are exactly the compact
form. `roundtrip` renders pretty, parses the text back and returns the
compact rendering of the result - equal to `stringify` of the original for
every representable value, and an `Err` if the pretty text does not parse.

### `query` - predicates and container views

| Function | Signature | Result |
| --- | --- | --- |
| `is_null` / `is_bool` / `is_number` / `is_string` / `is_array` / `is_object` | `fn is_x(value: Value) -> Bool` | Variant test. |
| `length` | `fn length(value: Value) -> Int` | Array items, object fields, string characters; 0 for `null`, bools and numbers. |
| `is_empty` | `fn is_empty(value: Value) -> Bool` | `length(value) == 0`. |
| `keys` | `fn keys(value: Value) -> [String]` | Object keys in order, else `[]`. |
| `values` | `fn values(value: Value) -> [Value]` | Object field values in order, else `[]`. |
| `entries` | `fn entries(value: Value) -> [Field]` | Object fields in order, else `[]`. |
| `array_items` | `fn array_items(value: Value) -> [Value]` | Array items, else `[]`. |
| `field_count` | `fn field_count(value: Value) -> Int` | Object fields, else 0. |
| `has_key` | `fn has_key(value: Value, key: String) -> Bool` | Object contains `key`. |

Wrong-kind views are empty, never errors.

### `pointer` - RFC 6901 JSON Pointer

```nv
struct PointerTokens:
    tokens: [String]
```

| Function | Signature |
| --- | --- |
| `parse_pointer` | `fn parse_pointer(text: String) -> Result<PointerTokens, String>` |
| `render_pointer` | `fn render_pointer(tokens: PointerTokens) -> String` |
| `segments` | `fn segments(tokens: PointerTokens) -> [String]` |
| `get_pointer` | `fn get_pointer(value: Value, tokens: PointerTokens) -> Option<Value>` |
| `has_pointer` | `fn has_pointer(value: Value, tokens: PointerTokens) -> Bool` |

The empty string is the whole document; any other pointer must start with
`/`. Tokens split on `/` (an empty token is allowed), `~1` decodes to `/`
and `~0` to `~` left to right (`~01` is `~1`). A dangling `~` or an unknown
escape is an error naming the offset. Resolution: array tokens are decimal
indices with no leading zero (except `0`), object tokens are keys, other
kinds have no children.

### `ops` - immutable path operations

```nv
enum PatchOp:
    PatchAdd(PointerTokens, Value)
    PatchReplace(PointerTokens, Value)
    PatchRemove(PointerTokens)
```

| Function | Signature |
| --- | --- |
| `set_pointer` | `fn set_pointer(value: Value, tokens: PointerTokens, next: Value) -> Result<Value, String>` |
| `remove_pointer` | `fn remove_pointer(value: Value, tokens: PointerTokens) -> Result<Value, String>` |
| `merge` | `fn merge(base: Value, overrides: Value) -> Value` |
| `patch` | `fn patch(value: Value, ops: [PatchOp]) -> Result<Value, String>` |

- `set_pointer`: replaces an existing member (object order kept) or
  appends a new field when the parent object exists; arrays are replaced by
  index only. Empty tokens replace the whole document. Missing parents and
  bad/out-of-range indices are errors naming the segment.
- `remove_pointer`: the target must exist; removing the root is an error
  (there is no document wrapper).
- `merge`: object fields merge recursively, arrays and scalars are
  replaced. Field order is the base order, then new override keys.
- `patch`: applies operations left to right and stops at the first error.
  `PatchAdd` also appends an array element when the index equals the
  length; `PatchReplace` and `PatchRemove` require the target to exist.

### `canonical` - reproducible text

| Function | Signature |
| --- | --- |
| `canonical` | `fn canonical(value: Value) -> String` |
| `canonical_equals` | `fn canonical_equals(a: Value, b: Value) -> Bool` |

Compact output with object fields sorted by key (stable UTF-8 byte order,
which is code point order); arrays keep their order. Equal documents that
differ only in object field order render identically, so the text is usable
as a hash or cache key. `canonical_equals` compares that text.

### `codec` - typed helpers

| Function | Signature |
| --- | --- |
| `encode_int` / `decode_int` | `fn encode_int(n: Int) -> Value` / `fn decode_int(value: Value) -> Result<Int, String>` |
| `encode_bool` / `decode_bool` | `fn encode_bool(b: Bool) -> Value` / `fn decode_bool(value: Value) -> Result<Bool, String>` |
| `encode_string` / `decode_string` | `fn encode_string(s: String) -> Value` / `fn decode_string(value: Value) -> Result<String, String>` |
| `encode_int_list` / `decode_int_list` | `fn encode_int_list(items: [Int]) -> Value` / `fn decode_int_list(value: Value) -> Result<[Int], String>` |
| `encode_result` / `decode_result` | `fn encode_result(r: Result<Int, String>) -> Value` / `fn decode_result(value: Value) -> Result<Int, String>` |

Every decoder rejects the wrong JSON kind with a message naming what was
expected. A result is tagged as `{"ok":true,"value":n}` or
`{"ok":false,"error":message}`; `decode_result(encode_result(r))` reproduces
`r`, and a malformed tagged object errors with a `malformed result object:`
prefix.

### `limits` - resource limits

```nv
struct Limits:
    max_bytes: Int
    max_depth: Int
```

| Function | Signature |
| --- | --- |
| `parse_limited` | `fn parse_limited(text: String, max_bytes: Int, max_depth: Int) -> Result<Value, String>` |
| `depth_of` | `fn depth_of(value: Value) -> Int` |
| `size_of` | `fn size_of(value: Value) -> Int` |
| `defaults` | `fn defaults() -> Limits` |

`defaults()` is 1 MiB (`1048576` bytes) and 128 levels. `parse_limited`
checks the byte size first (error names `max_bytes` and offset 0), then
scans nesting depth before the recursive parser runs (error names
`max_depth` and the character offset of the offending bracket; brackets in
strings do not count), then parses with the normal grammar. A negative
`max_depth` is rejected as a bad limit. `depth_of` is 0 for a scalar and
one plus the deepest child for containers; `size_of` counts `Value` nodes
(object keys are not nodes).

### `stream` - document streams

| Function | Signature |
| --- | --- |
| `parse_many` | `fn parse_many(text: String, max_documents: Int) -> Result<[Value], String>` |
| `count_documents` | `fn count_documents(text: String) -> Result<Int, String>` |

Whitespace-separated JSON documents in one text. `parse_many` stops at
`max_documents` (a non-positive cap yields `[]`; text after the cap is not
inspected) and reports the first malformed document with its character
offset. `count_documents` uses the same grammar without a cap and keeps
nothing.

## Limitations

- **Integers only.** `Int` is the language's only number type (signed
  64-bit), so a fraction or exponent is a named parse error, not a float.
- **`\uXXXX` above U+007F is rejected.** The language has no conversion from
  a code point to a `Char`, so the parser cannot construct the character. It
  reports the offset of the `u` instead of guessing. Raw non-ASCII text in a
  string is fine.
- **Objects are ordered lists, not maps.** Lookup is a linear scan; `equals`
  treats field order as significant (`canonical_equals` does not).
- **Values are move-only.** Every function consumes its argument; the
  `PointerTokens` and `PatchOp` values that contain lists are move-only too.
- **One flat namespace per compilation.** Imported modules share a name
  space, so helper names in this package are prefixed (`ptr_`, `ops_`,
  `canon_`, `codec_`, `lim_`, `pretty_`) to stay unique.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import parser
import value

match parser::parse("\{\"ok\": true\}"):
    Ok(root):
        match value::get(root, "ok"):
            Some(flag): println(value::stringify(flag))
            None: println("missing")
    Err(e): println("bad json: {e.message}")
```

The example continues with pretty printing, queries, pointers, set/merge,
canonical output, codecs, limits and streams.

## Tests

    noct test

Fourteen suites (`tests/*.nv`): the scaffold contract, the barrel surface,
parsing (values, escapes, nesting, every rejection with its offset), value
operations, stringify escaping, the parse/stringify round trip including
validation, and one suite per foundation module (`pretty`, `query`,
`pointer`, `ops`, `canonical`, `codec`, `limits`, `stream`).

## Dependencies

None beyond the language core.
