# json

A standalone JSON codec: value model, parser with offset-bearing errors,
compact and pretty renderers, query helpers, canonical output, deep merge,
structural validation and typed codecs - written in pure Noctivue with no
dependencies beyond the language core.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).
Contract: [`docs/JSON_FAMILY_PLAN.md`](../../docs/JSON_FAMILY_PLAN.md).

## API

Import the barrel with `import main` (or a module directly: `value`,
`parser`, `parse_error`, `pretty`, `query`, `canonical`, `ops`, `codec`,
`limits`).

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

## Escaping rules

`stringify` (and `pretty`, which shares the same `quote`) escapes:

| Input char | Output |
| --- | --- |
| `"` | `\"` |
| `\` | `\\` |
| newline | `\n` |
| carriage return | `\r` |
| tab | `\t` |
| other ASCII controls (code 0..31) | `\u00XX` (lowercase hex) |

Everything else is emitted unchanged, including `/` and raw non-ASCII text.
`validate`/`parse` accept the full short-escape set (`\" \\ \/ \b \f \n \r
\t`) plus ASCII `\uXXXX`; `\u` escapes above U+007F are rejected (see
Limitations).

## Duplicate-key rejection

An object with the same key twice is rejected by the parser with the offset
of the second key: `duplicate object key \`a\``. `validate` reports
hand-built duplicates at any depth as `<path>: duplicate key`, and `equals`
treats objects as ordered lists (so duplicate keys remain distinguishable).
`get` returns the first match.

## Query helpers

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

## Pretty printing

| Function | Signature |
| --- | --- |
| `pretty` | `fn pretty(value: Value, indent: Int) -> Result<String, String>` |
| `max_indent` | `fn max_indent() -> Int` |

`indent` is spaces per nesting level, `0..=8` (8 is `max_indent`); anything
else is an `Err` naming the range. Arrays and objects put one element per
line with a trailing comma on all but the last; empty containers stay
`[]` / `{}`; scalars, including string escaping, are exactly the compact
form.

## Canonical output

| Function | Signature |
| --- | --- |
| `canonical` | `fn canonical(value: Value) -> String` |
| `canonical_equals` | `fn canonical_equals(a: Value, b: Value) -> Bool` |

Compact output with object fields sorted by key (stable UTF-8 byte order,
which is code point order); arrays keep their order. Equal documents that
differ only in object field order render identically, so the text is usable
as a hash or cache key. `canonical_equals` compares that text.

## Merge

| Function | Signature |
| --- | --- |
| `merge` | `fn merge(base: Value, overrides: Value) -> Value` |

Object fields merge recursively; arrays and scalars are replaced by the
override. Field order is the base order, then new override keys in their
order.

## Typed codecs

| Function | Signature |
| --- | --- |
| `encode_int` / `decode_int` | `fn encode_int(n: Int) -> Value` / `fn decode_int(value: Value) -> Result<Int, String>` |
| `encode_bool` / `decode_bool` | `fn encode_bool(b: Bool) -> Value` / `fn decode_bool(value: Value) -> Result<Bool, String>` |
| `encode_string` / `decode_string` | `fn encode_string(s: String) -> Value` / `fn decode_string(value: Value) -> Result<String, String>` |
| `encode_int_list` / `decode_int_list` | `fn encode_int_list(items: [Int]) -> Value` / `fn decode_int_list(value: Value) -> Result<[Int], String>` |

Every decoder rejects the wrong JSON kind with a message naming what was
expected.

## Resource limits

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

## Package metadata

`api::package_name()` is `json`, with `package_domain`, `package_priority`,
`capabilities()` and `capability_count()`.

## Limitations

- **Integers only.** `Int` is the language's only number type (signed
  64-bit), so a fraction or exponent is a named parse error, not a float.
- **`\uXXXX` above U+007F is rejected.** The language has no conversion from
  a code point to a `Char`, so the parser cannot construct the character. It
  reports the offset of the `u` instead of guessing. Raw non-ASCII text in a
  string is fine.
- **Objects are ordered lists, not maps.** Lookup is a linear scan; `equals`
  treats field order as significant (`canonical_equals` does not).
- **Values are move-only.** Every function consumes its argument; lists of
  values are move-only too.
- **One flat namespace per compilation.** Imported modules share a name
  space, so helper names in this package are prefixed (`pretty_`, `canon_`,
  `ops_`, `lim_`) to stay unique.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import parse_error
import parser
import value

match parser::parse("\{\"ok\": true\}"):
    Ok(root):
        match value::get(root, "ok"):
            Some(flag): println(value::stringify(flag))
            None: println("missing")
    Err(e): println("bad json: {e.message}")
```

The example continues with pretty printing, queries, canonical output,
merge, codecs and limits.

## Tests

    noct test

Thirteen suites (`tests/*.nv`): the package contract, parsing (values,
nesting, every rejection with its offset), escapes and unicode, numbers and
Int boundaries, value operations, stringify escaping, pretty printing,
queries, canonical output, merge, typed codecs, limits (including deep
nesting) and the parse/stringify round trip.

## Dependencies

None beyond the language core.
