# json5

A JSON5 parser and renderer over the [`json`](../json) value model - written in
pure Noctivue. It reads the JSON5 superset of JSON into `json::value::Value` and
renders a `Value` back as compact or pretty JSON text.

Priority: **P1**. Domain: Serialization, Schemas & Data Formats.
Repository: <https://github.com/visionarysoftworks-sys/noctivue>.

## API

Import the barrel with `import main`, or a module directly (`parser`,
`parse_error`, `render`, `api`).

| Function | Signature | Notes |
| --- | --- | --- |
| `parse` | `fn parse(text: String) -> Result<Value, ParseError>` | One complete JSON5 document. |
| `render` | `fn render(value: Value) -> String` | Compact JSON (a subset of JSON5). |
| `pretty` | `fn pretty(value: Value, indent: Int) -> Result<String, String>` | One element per line; `indent` is `0..=8`. |
| `describe` | `fn describe(error: ParseError) -> String` | `JSON5 parse error at offset N: ...`. |

```nv
struct ParseError:
    offset: Int
    message: String
```

`Value` is `json::value::Value` - import `json::value` to build or inspect one.
`offset` is a **character offset** (0-based): `text[i]` indexes chars while
`String.length` counts UTF-8 bytes, so the two agree only for ASCII.

## Supported JSON5 superset

Everything JSON accepts, plus:

| Feature | Examples |
| --- | --- |
| Line and block comments | `// note`, `/* note */` |
| Unquoted object keys | `{a: 1, $b: 2, _c: 3, d9: 4}` |
| Single-quoted strings | `'text'`, `'a\'b'` |
| Trailing commas | `[1, 2,]`, `{a: 1,}` |
| Explicit plus sign | `+42` |
| Hexadecimal numbers | `0x1f`, `-0x10` |
| Leading/trailing decimal point | `.0`, `5.` |
| Exponents | `1e3`, `1.2e3`, `.5e1` |
| Extra whitespace | vertical tab, form feed, no-break space, BOM, U+2028/U+2029 |

String escapes: `\' \" \\ \b \f \n \r \t \v \0`, `\xHH`, `\uHHHH`, a
backslash before a line terminator (line continuation), and a backslash before
any other non-digit character, which stands for that character (`\/` is `/`).

## Numbers are integers

`json::Value::Number` holds a signed 64-bit `Int`, so a number is accepted only
when it denotes an exact integer in range:

- `5.`, `5.0`, `1e3`, `1.2e3`, `.5e1` and `0x2a` all parse;
- `1.5` and `.5` are rejected with `non-integer number is not representable
  (json Value is Int only)`;
- out-of-range magnitudes are rejected with `number out of range for Int`;
- `Infinity`, `-Infinity`, `NaN` and `+NaN` are **rejected by name** - the
  message says which one and why;
- leading zeros are read as decimal (`0123` is `123`).

## Other behavior

- Duplicate object keys are rejected at the offset of the second key, matching
  the `json` parser; objects stay ordered lists of fields.
- Rendering emits JSON text, which is valid JSON5, so `parse(render(v))`
  round-trips.
- Values are move-only: every operation consumes its argument.
- Non-ASCII `\uXXXX` escapes are rejected: the language has no code point to
  `Char` conversion. Raw non-ASCII text in a string is fine.

## Example

[`examples/minimal.nv`](examples/minimal.nv), run from the package root:

    noct run examples/minimal.nv

```nv
import json::value
import parse_error
import parser
import render

fn main():
    match parser::parse("\{ a: 'x', hex: 0x2a \}"):
        Err(e): println(parse_error::describe(e))
        Ok(root): println(render::render(root))
```

Output:

```text
{"a":"x","hex":42}
```

## Tests

    noct test

Five suites (`tests/*.nv`): the package contract, accepted JSON5 forms,
rejections with offsets and named messages, the renderers plus round trip, and
the barrel exports.

## Dependencies

- `json =0.0.1` (registry) for `Value`, its constructors and the renderers.
