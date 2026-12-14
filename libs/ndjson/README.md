# ndjson

Newline-delimited JSON (NDJSON / JSON Lines) over the [`json`](../json) value
model - written in pure Noctivue. Each non-blank line is one complete JSON
document, parsed into `json::value::Value` with offset-bearing errors.

Priority: **P1**. Domain: Serialization, Schemas & Data Formats.
Repository: <https://github.com/visionarysoftworks-sys/noctivue>.

## API

Import the barrel with `import main`, or a module directly (`documents`,
`parse_error`, `api`).

| Function | Signature | Notes |
| --- | --- | --- |
| `parse_lines` | `fn parse_lines(text: String) -> Result<[Value], ParseError>` | Every non-blank line. |
| `parse_limited` | `fn parse_limited(text: String, max_documents: Int) -> Result<[Value], ParseError>` | Fails past `max_documents`; negative limits are rejected. |
| `count` | `fn count(text: String) -> Result<Int, ParseError>` | Number of documents. |
| `render` | `fn render(values: [Value]) -> String` | One compact document per line, each `\n`-terminated. |
| `render_pretty` | `fn render_pretty(values: [Value], indent: Int) -> Result<String, String>` | Pretty blocks; `indent` is `0..=8`. |

`Value` is `json::value::Value`; `ParseError` is the shared
`json::parse_error::ParseError`:

```nv
struct ParseError:
    offset: Int
    message: String
```

## Format rules

- A document is one line. It is parsed with the strict JSON grammar, so
  comments, trailing commas and multi-line documents are rejected.
- Blank lines - only spaces, tabs or `\r` - are skipped.
- CRLF works: the trailing `\r` is JSON whitespace.
- The final line does not need a newline.
- A UTF-8 BOM at the start of a line is not JSON whitespace and is rejected.

## Offsets

`offset` is a **global character offset** into the whole input: the line's
start offset plus the local offset reported by the JSON parser. `text[i]`
indexes chars while `String.length` counts UTF-8 bytes, so char and byte
offsets agree only for ASCII input.

## Document limits

`parse_limited(text, max_documents)` fails at the line offset of the
`(max_documents + 1)`-th document:

```text
document limit exceeded: max_documents = 2
```

`max_documents` must be `>= 0`; `0` accepts only blank input. A negative limit
is an error at offset 0. `parse_lines` is the unlimited form.

## Rendering

`render` emits each document with `json::value::stringify` followed by `\n`:

```text
{"id":1}
{"id":2}
```

`render_pretty` writes each document as a pretty JSON block followed by `\n`.
It is a debugging form - the output is no longer one document per line - and
rejects an indentation outside `0..=8`.

## Example

[`examples/minimal.nv`](examples/minimal.nv), run from the package root:

    noct run examples/minimal.nv

```text
count: 3
compact:
{"id":1,"name":"first"}
{"id":2,"name":"second"}
{"id":3,"name":"third"}
...
```

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract, line parsing and offsets,
rendering and round trip, and the barrel exports.

## Dependencies

- `json =0.0.1` (registry) for `Value`, the strict JSON line parser, the
  pretty printer and `ParseError`.
