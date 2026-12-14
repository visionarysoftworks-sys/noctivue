# csv

A standalone RFC 4180 CSV codec: a table model, a parser with line-bearing
errors, a canonical renderer and named-column access - written in pure
Noctivue with no dependencies beyond the language core.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `parser`,
`table`, `render`, `error`).

### `Table` - the model

```nv
struct Table:
    header: [String]
    rows: [[String]]

struct CsvError:
    line: Int
    message: String
```

The language has no map type, so a table is a header record plus data
records, and a column is found by scanning the header. `Table` contains
lists, so it is move-only: every operation consumes the table it inspects.

| Function | Signature |
| --- | --- |
| `make_table` | `fn make_table(header: [String], rows: [[String]]) -> Table` |
| `row_count` | `fn row_count(value: Table) -> Int` |
| `column_count` | `fn column_count(value: Table) -> Int` |
| `column` | `fn column(value: Table, name: String) -> Result<[String], String>` |

`column` returns every cell of the first header match, in row order. It is
an `Err` when the name is absent (`no such column: <name>`) or a hand-built
row is too short to reach the column index.

### Parsing

| Function | Signature |
| --- | --- |
| `parse` | `fn parse(text: String) -> Result<Table, CsvError>` |
| `parse_without_header` | `fn parse_without_header(text: String) -> Result<[[String]], CsvError>` |
| `csv_error` | `fn csv_error(line: Int, message: String) -> CsvError` |
| `describe` | `fn describe(error: CsvError) -> String` |

`parse` treats the first record as the header; `parse_without_header`
returns every record as a row (so it pairs with `render_rows`).

Accepted:

- CRLF, LF and lone-CR record separators; the final line ending is optional.
- Quoted fields with embedded commas, line endings and doubled `""` quotes.
- Empty fields, empty records (a blank line is one empty field), spaces as
  data.
- Empty text: no records, so `parse("")` is an empty table.

Rejected, with the 1-based physical line:

- Ragged records (a different field count than the first record) - the RFC
  shape is one width per file, never a silent pad or truncate.
- A bare `"` in an unquoted field, an unterminated quoted field, or text
  after a closing quote that is not a comma or line ending.

`describe` renders `CSV error at line <n>: <message>`.

### Rendering

| Function | Signature |
| --- | --- |
| `render` | `fn render(value: Table) -> String` |
| `render_rows` | `fn render_rows(rows: [[String]]) -> String` |
| `render_row` | `fn render_row(fields: [String]) -> String` |
| `render_field` | `fn render_field(field: String) -> String` |

Records end with CRLF (RFC 4180), every record gets one, and a field is
quoted only when it contains a comma, a quote, CR or LF. An entirely empty
table renders as empty text. `render(parse(text))` is canonical text and
`parse_without_header(render_rows(rows))` returns `rows`.

## Round trip

```text
parse(render(parse(text)))  ==  parse(text)
```

A one-field record whose field is empty is an empty line: it parses back as
one empty field, and a field that holds a quote round-trips through `""`.
A hand-built record with zero fields renders as an empty line too, but parses
back as one empty field - only parsed shapes round-trip exactly.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import error
import parser
import table

match parser::parse("name,role\nada,engineer\n"):
    Ok(doc):
        match table::column(doc, "name"):
            Ok(names): println("first: " + names[0])
            Err(e): println("column error: " + e)
    Err(e): println("bad csv: " + error::describe(e))
```

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract, parsing (records,
quoting, line endings, empty fields, every rejected shape with its line),
rendering (quoting rules, CRLF, round trips) and table accessors (counts,
named columns, duplicate names, ragged tables).

## Limitations

- **No streaming.** The whole text is parsed into a table; a streaming
  record reader is future work.
- **One width per file.** Ragged records are rejected rather than padded.
- **Header interpretation is positional.** Duplicate header names: the
  first match wins in `column`.
- **Values are move-only.** Every function consumes its argument; re-parse
  when you need the same table twice.
