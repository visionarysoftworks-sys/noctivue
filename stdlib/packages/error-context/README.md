# error_context

One rich error record that every layer can attach context to: a message, a
machine-readable code, an optional source span, ordered metadata, and a
cause. It is pure value data - no I/O, no globals, no hidden state - so a
lexer, a runtime and an application can all enrich the same record.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Error Context").

## Modules

| Module | Responsibility |
| --- | --- |
| `context` | `ErrorContext`; `new`, the `with_*` builders, field accessors, `is_empty`, `validate` |
| `rendering` | `render` (single line) and `render_multiline` |
| `chain` | `chain_length` and `merge` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`error_context`):

```noctivue
import @error_context
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import context
import rendering
import chain
```

## The record

```noctivue
ErrorContext {
    message: String,
    code: String,
    span_start: Int,
    span_end: Int,
    has_span: Bool,
    cause: String,
    metadata: [[String]]
}
```

There are no tuples in the language, so metadata entries are 2-element
`[key, value]` lists.

## Public API

| Item | Signature | Meaning |
| --- | --- | --- |
| `new` | `(String) -> Result<ErrorContext, String>` | Message only; rejects the empty message. |
| `with_message` | `(ErrorContext, String) -> Result<ErrorContext, String>` | Replace the message; rejects empty. |
| `with_code` | `(ErrorContext, String) -> Result<ErrorContext, String>` | Set the code; `""` clears it. |
| `with_span` | `(ErrorContext, Int, Int) -> Result<ErrorContext, String>` | Attach `[start, end)`; rejects negative or inverted ranges. |
| `with_cause` | `(ErrorContext, String) -> Result<ErrorContext, String>` | Set the cause; `""` clears it. |
| `with_metadata` | `(ErrorContext, String, String) -> Result<ErrorContext, String>` | Append a pair; rejects an empty key. |
| `message` / `code` / `span_start` / `span_end` / `has_span` / `cause` / `metadata` | accessors | Field reads; absent values are `""`, `0` or `false`. |
| `is_empty` | `(ErrorContext) -> Bool` | True only when the record carries nothing at all. |
| `validate` | `(ErrorContext) -> Result<ErrorContext, String>` | Re-check every invariant of a hand-built record. |
| `render` / `render_multiline` | `(ErrorContext) -> String` | Stable text forms. |
| `chain_length` | `(ErrorContext) -> Int` | 0 without a cause, otherwise 1 + nested causes. |
| `merge` | `(ErrorContext, ErrorContext) -> ErrorContext` | Keep the outer record, fold the inner one into the cause. |

Every builder returns `Result` so a chain can be sequenced uniformly with
`?`, even for the setters that cannot currently fail.

## Invariants

`validate` enforces:

- `message` is non-empty;
- with `has_span` true, `0 <= span_start <= span_end`;
- with `has_span` false, both endpoints are 0;
- every metadata entry is a `[key, value]` pair (length 2) with a non-empty
  key.

`code`, `cause` and metadata values are free-form. Metadata is an ordered
bag: entries keep insertion order and duplicate keys are preserved, not
merged.

## Rendering

`render` produces one line:

```text
message [code] @start..end (key=value, key=value) caused by: cause
```

Each section is omitted when absent, in that order. `render_multiline`
produces one section per line:

```text
message
  code: CODE
  span: start..end
  metadata:
    key: value
  caused by: cause
```

Both forms are deterministic; a malformed metadata entry renders as
`<invalid>` / `<invalid metadata entry>` instead of panicking.

## Chains

`merge(outer, inner)` keeps the outer message, code, span and metadata, and
renders `inner` into `cause`. If the outer record already had a cause, the
new one is appended after a `caused by:` marker, so repeated merges form one
linear chain:

```text
save failed caused by: write failed caused by: disk full caused by: no space
```

`chain_length` is 0 when `cause` is empty, otherwise 1 plus the number of
`caused by:` markers. It is a structural count over the canonical text
`merge` writes; a free-form cause set with `with_cause` counts as depth 1
unless it happens to contain the marker itself.

## Example

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
failed to open config [E104] @12..20 (path=config.nv) caused by: permission denied [E403]
failed to open config
  code: E104
  span: 12..20
  metadata:
    path: config.nv
  caused by: permission denied [E403]
chain length: 1
```

## Tests

    noct test

Eight suites cover construction and defaults, empty-message rejection,
span acceptance/rejection/replacement, metadata ordering and duplicates,
exact single-line and multi-line rendering with stability checks, merge and
nested chain depth, `validate` on hand-built valid and invalid records, the
barrel surface, and the package metadata smoke test.

## Limitations

- A span is two offsets only: it carries no file identity. Pair it with
  `source-span`/`source-map` when a source name is needed.
- `with_metadata` grows the list with `list_append_builtin`, which native
  backends do not implement in this checkout; metadata-building code is
  interpreter/VM-only for now, like the rest of the stdlib collection
  helpers.
- `chain_length` is a text heuristic over `cause`, not a stored depth: a
  message that itself contains `caused by:` inflates the count, and
  `with_cause` text is not parsed as a chain.
- Metadata has no lookup helper in this version: read the `[[String]]` bag
  and scan it, or render it.
