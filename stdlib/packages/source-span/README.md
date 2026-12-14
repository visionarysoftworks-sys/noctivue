# source_span

`SourceSpan` is a half-open byte range `[start, end)` into one source text,
plus the small range algebra and text projection that diagnostics, lexers and
source maps need. It is pure value data: no I/O, no globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Source Span").

## Modules

| Module | Responsibility |
| --- | --- |
| `span` | `SourceSpan`; `new`, `start`, `end`, `length`, `is_empty`, `contains`, `contains_span`, `merge`, `overlap`, `clamp`, `offset_from`, `describe` |
| `text` | `slice` and `line_column` over a span, returning `LineColumn { line, column }` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all three namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`source_span`):

```noctivue
import @source_span
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import span
import text
```

## Example

```noctivue
import span
import text

fn main():
    match span::new(7, 12):
        Ok(word):
            let shown = span::describe(word)
            println(shown)
            match text::slice(word, "hello, world"):
                Ok(piece): println(piece)
                Err(e): println(e)
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
span: 7..12 (5 bytes)
slice: world
offset 8 is line 2, column 3
merged: 4..20 (16 bytes)
```

## Semantics

- A span is half-open: `start` is included, `end` is excluded. Empty spans
  (`start == end`) are valid insertion points that contain no offset.
- Offsets are UTF-8 **byte** offsets, matching `String.length` and the
  compiler's spans. `text::slice` and `text::line_column` walk character
  widths rather than assuming one byte per character.
- `new` rejects negative endpoints and inverted ranges (`end < start`).
- `contains` uses `[start, end)`; `contains_span` includes endpoints, so an
  empty inner span at the outer end point is contained.
- `merge` is set union and order-independent: it covers the gap between two
  disjoint spans.
- `overlap` is half-open: touching spans (`0..5`, `5..10`) do not overlap and
  empty spans never overlap anything.
- `clamp` fits a span into `[0, text_length]`, treats a negative length as 0,
  and repairs an inverted span by ordering its endpoints.
- `offset_from(base, relative)` rebases a relative span: `base + start`,
  `base + end`.
- `describe` renders `"start..end (length bytes)"`.
- `line_column` is 1-based for both line and column, accepts `offset ==
  text.length`, and counts only `'\n'` as a line separator.

## Tests

    noct test

`tests/span_test.nv` covers construction and rejection, predicates, merge,
overlap, clamp (including inversion repair) and rebasing.
`tests/text_test.nv` covers ASCII and multi-byte slicing, bounds and boundary
errors, and line/column projection across LF, CRLF and multi-byte text.
`tests/smoke_test.nv` checks the package metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh value; a
`SourceSpan` carries no reference to the text it describes, so callers own
both independently. Fallible operations return `Result<T, String>` with a
specific message - negative or inverted spans, out-of-bounds slices, and
offsets that fall inside a multi-byte character are errors, never silent
rounding or clamping.

## Limitations

- A span has no source identity: it is only two offsets. Pair it with
  `source-map`/`diagnostic-engine` when a file name or mapping is needed.
- `line_column` columns count characters, not display cells: a tab is one
  column, and `'\r'` in a CRLF pair is an ordinary character (only `'\n'`
  advances the line). Multi-byte characters count as one column.
- `slice` and `line_column` reject offsets that are not character
  boundaries; a byte offset taken from an arbitrary integer may not be
  usable even when it is in bounds.
- `clamp` cannot know which text a span belongs to; it only enforces the
  numeric range and ordering.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
- Qualified calls are rewritten to flat names by the linker, so a local
  named `start` or `end` shadows `span::start`/`span::end`. Name locals
  distinctly in modules that call those accessors.
