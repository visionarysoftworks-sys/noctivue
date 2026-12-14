# tsv

A standalone tab-separated-values codec with a documented backslash
escaping rule: a table model, a parser with line-bearing errors, a
canonical renderer and named-column access - written in pure Noctivue with
no dependencies beyond the language core.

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

struct TsvError:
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
| `parse` | `fn parse(text: String) -> Result<Table, TsvError>` |
| `parse_without_header` | `fn parse_without_header(text: String) -> Result<[[String]], TsvError>` |
| `tsv_error` | `fn tsv_error(line: Int, message: String) -> TsvError` |
| `describe` | `fn describe(error: TsvError) -> String` |

`parse` treats the first record as the header; `parse_without_header`
returns every record as a row (so it pairs with `render_rows`).

## Escaping rule

TSV has no quoting, so a field is written literally except for these
sequences:

| Source | Value |
| --- | --- |
| `\t` | tab |
| `\n` | newline |
| `\r` | carriage return |
| `\\` | backslash |

A raw tab separates fields and a raw line ending ends a record, so tabs and
line endings inside a field are always escaped. Any other backslash
sequence - including a trailing lone `\` - is an error naming its line.
There is no quoting: `"` is an ordinary character.

Accepted:

- CRLF, LF and lone-CR record separators; the final line ending is optional.
- Empty fields, empty records (a blank line is one empty field), spaces as
  data.
- Empty text: no records, so `parse("")` is an empty table.

Rejected, with the 1-based physical line:

- Ragged records (a different field count than the first record).
- Unknown escape sequences and a trailing backslash.

`describe` renders `TSV error at line <n>: <message>`.

### Rendering

| Function | Signature |
| --- | --- |
| `render` | `fn render(value: Table) -> String` |
| `render_rows` | `fn render_rows(rows: [[String]]) -> String` |
| `render_row` | `fn render_row(fields: [String]) -> String` |
| `render_field` | `fn render_field(field: String) -> String` |

Fields escape `\`, tab, CR and LF; records join fields with tabs and end
with CRLF. An entirely empty table renders as empty text.
`render(parse(text))` is canonical text and
`parse_without_header(render_rows(rows))` returns `rows`.

## Round trip

```text
parse(render(parse(text)))  ==  parse(text)
```

A one-field record whose field is empty is an empty line: it parses back as
one empty field. A hand-built record with zero fields renders as an empty
line too, but parses back as one empty field - only parsed shapes round-trip
exactly.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import error
import parser
import table

match parser::parse("name\trole\nada\tengineer\n"):
    Ok(doc):
        match table::column(doc, "name"):
            Ok(names): println("first: " + names[0])
            Err(e): println("column error: " + e)
    Err(e): println("bad tsv: " + error::describe(e))
```

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract, parsing (records,
escapes, line endings, empty fields, every rejected shape with its line),
rendering (escaping, CRLF, round trips) and table accessors (counts, named
columns, duplicate names, ragged tables).

## Limitations

- **No streaming.** The whole text is parsed into a table.
- **One width per file.** Ragged records are rejected rather than padded.
- **No quoting.** Values that need tabs, line endings or a backslash are
  escaped, not quoted; a field that should keep a literal backslash must
  write `\\`.
- **Header interpretation is positional.** Duplicate header names: the
  first match wins in `column`.
- **Values are move-only.** Every function consumes its argument; re-parse
  when you need the same table twice.
