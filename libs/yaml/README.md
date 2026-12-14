# yaml

A YAML-subset codec built on the shared `data_model` value tree: parse
indentation-based documents into `data_model::Value`, render the same subset
back to text, and read mapping keys and sequence elements. Pure Noctivue; no
dependencies beyond `data_model`.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## Dependencies

`data_model = 0.0.1` - the shared `Value` tree (`null`, `bool`, `int`,
`float`, `text`, `bytes`, `array`, `object`). This package owns only YAML
syntax; every value it produces or consumes is `data_model::Value`.

## API

Import the barrel with `import main`, or a module directly: `parser`,
`parse_error`, `render`, `query`.

| Function | Signature | Notes |
| --- | --- | --- |
| `parse` | `fn parse(text: String) -> Result<Value, ParseError>` | One document; an empty document is `null`. |
| `render` | `fn render(value: Value) -> Result<String, String>` | Block-style output with a trailing newline. |
| `get` | `fn get(value: Value, key: String) -> Option<Value>` | Mapping key; `None` for a non-mapping or a missing key. |
| `index` | `fn index(value: Value, i: Int) -> Option<Value>` | Sequence element, bounds-checked. |
| `describe` | `fn describe(error: ParseError) -> String` | One-line message with position. |
| `error_code` | `fn error_code(error: ParseError) -> String` | The named prefix, e.g. `unsupported_anchor`. |
| `unsupported_kind` | `fn unsupported_kind(error: ParseError) -> Option<String>` | `anchor`, `alias`, `tag`, `flow_style`, `folded_scalar` or `directive`. |

```nv
struct ParseError:
    line: Int      // 1-based
    column: Int    // 1-based, in characters
    message: String
```

## Supported YAML subset

- Indentation-based block mappings and sequences, with spaces for indent
  (tabs in indentation are a named error).
- Sequence items may be scalars, nested blocks, or mappings/sequences that
  start on the dash line (`- name: a`, `- - x`).
- A sequence may sit at the same indent as its key:
  `items:` followed by `- a` lines.
- Scalars: plain strings, integers, booleans (`true`/`false`, any case), and
  null (`null`, `~`, any case).
- Single-quoted strings (`''` is one quote) and double-quoted strings with
  the escapes `\" \\ \n \t \r \0 \uXXXX`.
- Comments: `#` at line start or after whitespace, outside strings.
- Literal block scalars: `|` (clip), `|-` (strip), `|+` (keep).
- Empty flow collections `{}` and `[]`.
- An optional leading `---` and a closing `...`.

## Named errors

| Code | Meaning |
| --- | --- |
| `unsupported_anchor` | `&name` anchors are not supported. |
| `unsupported_alias` | `*name` aliases are not supported. |
| `unsupported_tag` | `!tag` / `!!type` tags are not supported. |
| `unsupported_flow_style` | Non-empty `[...]` / `{...}` flow collections. |
| `unsupported_folded_scalar` | `>` folded block scalars. |
| `unsupported_directive` | `%YAML` / `%TAG` directives. |
| `unsupported_float` | A float-shaped scalar (`1.5`, `1e3`); **floats are rejected**, matching the JSON-family integer rule. |
| `bad_indent` | A tab in indentation. |

Other errors (unterminated strings, unexpected indentation, empty keys,
trailing content after a document, integer overflow, bad escapes) carry their
message without a named prefix; `error_code` returns the whole message for
those.

## Rendering

Mappings and sequences render as indented blocks (two spaces per level);
sequence items that are mappings put their first key on the dash line.
Scalars render plain when unambiguous and double-quoted otherwise, so text
that looks like a number, boolean or null round-trips as text.

`render` supports `Null`, `Bool`, `Int`, `Text`, `Array` and `Object`.
`Float` and `Bytes` are named errors (`unsupported_float`,
`unsupported_bytes`): this subset neither parses nor renders them.

Round trips (`parse(render(v))` structurally equals `v`) hold for supported
values.

## Limitations

- **Subset, not full YAML.** No anchors/aliases/tags/merge keys, directives,
  flow collections (except empty), folded scalars, multi-document streams,
  complex keys, or timestamps. Plain multi-line scalars are not joined.
- **Mapping keys are text.** A non-text key (`1: a`) is a parse error
  because `data_model::Field.key` is a `String`.
- **Integers only** (`Int`, signed 64-bit); the parser checks overflow, and
  float-shaped scalars are a named error rather than text.
- **`\uXXXX` above U+007F is rejected.** The language has no conversion from
  a code point to a `Char`. Raw non-ASCII text is fine.
- **Mappings are ordered lists, not maps.** `data_model` keeps document
  order; lookup is a linear scan.
- **Values are move-only.** Every operation consumes its argument; re-parse
  when you need the same tree twice.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import parser
import query

match parser::parse("name: gateway\nports:\n  - 80\n  - 443"):
    Ok(root):
        match query::get(root, "name"):
            Some(v): println("name found")
            None: println("missing")
    Err(e): println("bad yaml at line {e.line}")
```

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract, parsing (documents and
every rejected form with its code and position), rendering (supported values,
named unsupported kinds, round trip), and mapping/sequence queries.
