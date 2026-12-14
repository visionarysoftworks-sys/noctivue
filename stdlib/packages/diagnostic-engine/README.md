# diagnostic-engine

Structured compiler and runtime diagnostics: a severity, a stable code, a
message, a source span, secondary labels and notes - plus deterministic
ordering and both a human-readable and a machine-readable renderer.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## API

Import the barrel (`lib/main.nv`); every item below is available flat, and
the module namespaces (`severity`, `diagnostic`, `collection`, `text`,
`json`, `api`) are re-exported as well.

### `severity`

| Item | Signature | Meaning |
| --- | --- | --- |
| `Severity` | `enum Severity: Error() Warning() Note() Help()` | Unit variants; use them bare (`Error`). |
| `severity_name` | `(Severity) -> String` | `error`, `warning`, `note`, `help`. |
| `severity_rank` | `(Severity) -> Int` | `Error` 3, `Warning` 2, `Note` 1, `Help` 0. |
| `severity_from_name` | `(String) -> Result<Severity, String>` | Lowercase names only; anything else is an error. |

### `diagnostic`

| Item | Signature | Meaning |
| --- | --- | --- |
| `Label` | `{ start: Int, end: Int, message: String }` | A secondary half-open byte span and its explanation. |
| `Diagnostic` | `{ severity, code, message, span_start, span_end, labels, notes }` | The record. `labels`/`notes` preserve insertion order. |
| `diagnostic` | `(Severity, String, String, Int, Int) -> Result<Diagnostic, String>` | Validated constructor. |
| `with_label` / `with_note` | `(Diagnostic, …) -> Diagnostic` | Append one label / note; returns a fresh record. |
| `span_length` | `(Diagnostic) -> Int` | `span_end - span_start`. |
| `is_error` | `(Diagnostic) -> Bool` | Severity is `Error`. |

`diagnostic` rejects a negative endpoint, an inverted span (`end < start`),
an empty code, and an empty message. `start == end` is allowed: it is the
empty span, a valid insertion point. Nothing is clamped or silently
repaired.

### `collection`

| Item | Signature | Meaning |
| --- | --- | --- |
| `emit` | `([Diagnostic], Diagnostic) -> [Diagnostic]` | Stable append. |
| `count_by_severity` | `([Diagnostic], Severity) -> Int` | Count matching one level. |
| `has_errors` | `([Diagnostic]) -> Bool` | At least one `Error`. |
| `filter_by_severity` | `([Diagnostic], Severity) -> [Diagnostic]` | Keep one level, preserving order. |
| `compare_diagnostics` | `(Diagnostic, Diagnostic) -> Int` | Total order, `-1`/`0`/`1`. |
| `sort_deterministic` | `([Diagnostic]) -> [Diagnostic]` | Stable insertion sort by that order. |

The sort keys, in order: severity rank **descending**, then `span_start`
ascending, then `code` ascending, then `message` ascending. Equal keys keep
their insertion order, so the result depends only on the input sequence.
The input list is never mutated.

### `text` and `json`

| Item | Signature | Meaning |
| --- | --- | --- |
| `render_text` | `(Diagnostic) -> String` | Stable single record, no trailing newline. |
| `render_json` | `(Diagnostic) -> String` | Single-line JSON object, fixed field order. |
| `json_escape` | `(String) -> String` | Escape a JSON string body (no surrounding quotes). |

## Text format

```
error[E0001]: undefined name `foo`
  --> 12..15
  = 12..15: here
  = note: did you mean `bar`?
```

The header is `severity[code]: message`, the arrow line carries the primary
span, and each label and note gets one `= …` line in record order. Spans are
half-open byte ranges (`start..end`), not line/column pairs: resolving them
against source text is a source-map concern, deliberately not part of this
package. No source excerpt is printed - the record carries no source text.

## JSON format

One object, fixed field order:

```json
{"severity":"error","code":"E0001","message":"boom","span":{"start":4,"end":9},"labels":[{"start":4,"end":6,"message":"first"}],"notes":["check this"]}
```

Escaping covers `"` and `\`, the short control escapes `\n`, `\r`, `\t`, and
every other C0 control character as `\u00XX`. Non-ASCII text passes through
unchanged (UTF-8 is valid JSON). The output is written by hand - no
serializer dependency.

## Example

```nv
import diagnostic
import json
import severity
import text

fn main():
    match diagnostic::diagnostic(severity::Error, "E0001", "boom", 4, 9):
        Ok(d):
            let marked = diagnostic::with_note(d, "check this")
            println(text::render_text(marked))
            println(json::render_json(marked))
        Err(e):
            println("bad diagnostic: {e}")
```

A runnable tour (build, label, sort, count, filter, render) lives in
[`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Tests

    noct test

Six suites cover the severity vocabulary, record validation and ordered
accumulation, collection ordering (including stability and input purity),
text/JSON rendering, JSON escaping, and the barrel surface.

## Limitations

- Growth (`emit`, `filter_by_severity`, `with_label`, `with_note`) uses the
  language's `list_append_builtin`, like `stdlib/collections`; the language
  has no `push` syntax and `+` does not concatenate lists.
- Spans are byte offsets into one source text; there is no source map,
  line/column resolution, or file path in the record.
- Enums are move-only, so the `with_*` helpers return a fresh record rather
  than mutating in place.
- `render_text` does not wrap long lines or draw source excerpts; it is a
  stable data dump, not a terminal-aware renderer.
