# json

A JSON tree, parser, renderer and accessors, written in pure Noctivue.
No builtin JSON support is used: the whole codec is in `lib/`.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import main` (or a module directly: `value`,
`parser`, `parse_error`).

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

## Limitations

- **Integers only.** `Int` is the language's only number type (signed
  64-bit), so a fraction or exponent is a named parse error, not a float.
- **`\uXXXX` above U+007F is rejected.** The language has no conversion from
  a code point to a `Char`, so the parser cannot construct the character. It
  reports the offset of the `u` instead of guessing. Raw non-ASCII text in a
  string is fine.
- **Objects are ordered lists, not maps.** Lookup is a linear scan; `equals`
  treats field order as significant.
- **Values are move-only.** `get`, `index`, `validate`, `equals` and
  `stringify` consume their argument.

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

## Tests

    noct test

Six suites (`tests/*.nv`): the scaffold contract, the barrel surface, parsing
(values, escapes, nesting, every rejection with its offset), value operations,
stringify escaping, and the parse/stringify round trip including validation.

## Dependencies

None beyond the language core.
