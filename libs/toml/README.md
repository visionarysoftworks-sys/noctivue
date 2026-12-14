# toml

A TOML-subset codec built on the shared `data_model` value tree: parse text
into `data_model::Value`, render the same subset back to text, and read dotted
keys. Pure Noctivue; no dependencies beyond `data_model`.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## Dependencies

`data_model = 0.0.1` - the shared `Value` tree (`null`, `bool`, `int`,
`float`, `text`, `bytes`, `array`, `object`). This package owns only TOML
syntax; every value it produces or consumes is `data_model::Value`.

## API

Import the barrel with `import main`, or a module directly: `parser`,
`parse_error`, `render`, `query`.

| Function | Signature | Notes |
| --- | --- | --- |
| `parse` | `fn parse(text: String) -> Result<Value, ParseError>` | Full document to an object. |
| `render` | `fn render(value: Value) -> Result<String, String>` | Inverse of `parse` for supported shapes. |
| `get` | `fn get(value: Value, dotted_key: String) -> Option<Value>` | `a.b.c` lookup in nested objects. |
| `describe` | `fn describe(error: ParseError) -> String` | One-line message with position. |
| `error_code` | `fn error_code(error: ParseError) -> String` | The named prefix, e.g. `unsupported_float`. |

```nv
struct ParseError:
    line: Int      // 1-based
    offset: Int    // 0-based char offset inside the line
    message: String
```

`offset` is a character offset because `text[i]` indexes chars; for ASCII
lines char and byte offsets agree.

## Supported TOML subset

- Comments: `#` to the end of the line, outside strings.
- Keys: bare (`A-Z a-z 0-9 _ -`) and basic quoted keys, dotted keys
  (`a.b.c = 1`).
- Tables: `[table]`, nested `[a.b]`, and `[[array-of-tables]]` (arrays of
  objects). Entries after a header belong to that table, as in TOML.
- Values: basic strings with escapes, decimal integers (with optional `+` or
  `-`), booleans, and single-line arrays (nested, trailing comma allowed).
- Basic-string escapes: `\" \\ \b \t \n \f \r` and `\uXXXX` for code points
  up to U+007F.

## Named errors

| Code | Meaning |
| --- | --- |
| `unsupported_float` | A float (`1.5`, `1e3`). **Floats are rejected**, not parsed: `data_model` has a `Float` kind, but this subset keeps to integers, matching the JSON-family rule. |
| `unsupported_inline_table` | `{ a = 1 }` inline tables are not supported. |
| `unsupported_literal_string` | `'literal'` strings are not supported. |
| `unsupported_multiline_string` | `"""..."""` / `'''...'''` are not supported. |
| `unsupported_unicode_escape` | `\UXXXXXXXX` escapes are not supported. |
| `unsupported_date_time` | Date/time values are not supported. |
| `duplicate_key` | The same key is defined twice. |

Other errors (unterminated strings/arrays, missing `=`, bad escapes, integer
overflow, leading zeros, trailing text) carry their message without a named
prefix; `error_code` returns the whole message for those.

## Rendering

`render` writes object entries in document order. Object values open a
`[table]` section; a non-empty array whose elements are all objects opens one
`[[array-of-tables]]` section per element. Scalars and other arrays render as
`key = value` lines.

Round-trips (`parse(render(v))` structurally equals `v`) are guaranteed for
values whose tables are written in a representable order:

- at the root, scalar entries must come before table entries - TOML cannot
  return to the root table;
- inside an `[[array-of-tables]]` element, scalar entries must come before
  sub-table entries - a new `[[name]]` header appends a new element.

Elsewhere a table is reopened by writing its header again, which the parser
accepts. Unrepresentable orders return an error instead of silently
reordering.

Unsupported kinds are named errors: `unsupported_null` (TOML has no null),
`unsupported_float`, `unsupported_bytes`, and `unsupported_inline_table` for
an object nested inside an inline array.

## Limitations

- **Subset, not full TOML 1.0.** No floats, inline tables, literal or
  multi-line strings, date/times, or multi-line arrays.
- **Integers only** (`Int`, signed 64-bit); the parser checks overflow.
- **`\uXXXX` above U+007F is rejected.** The language has no conversion from a
  code point to a `Char`, so the parser cannot construct the character. Raw
  non-ASCII text in a string is fine.
- **Repeated table headers are idempotent.** TOML proper rejects defining a
  table twice; this subset allows it (needed by the renderer to reopen a
  table), and a header naming an array of tables reopens its last element.
- **Objects are ordered lists, not maps.** `data_model` keeps document order;
  lookup is a linear scan.
- **Values are move-only.** Every operation consumes its argument; re-parse
  when you need the same tree twice.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import parser
import query

match parser::parse("[server]\nport = 8080"):
    Ok(root):
        match query::get(root, "server.port"):
            Some(v): println("port found")
            None: println("missing")
    Err(e): println("bad toml at line {e.line}")
```

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract, parsing (documents and
every rejected form with its code and position), rendering (supported shapes
round-trip; unsupported kinds and orders are named errors), and dotted-key
queries.
