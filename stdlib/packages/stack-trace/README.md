# stack_trace

A `StackTrace` is an ordered stack of named call sites (`Entry`), plus the
small stack algebra and stable text rendering that diagnostics, backtraces and
crash reports need. It is pure value data: no I/O, no globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Stack Trace").

## Modules

| Module | Responsibility |
| --- | --- |
| `entry` | `Entry { function, location }`; `entry`, `matches`, `text_contains` |
| `trace` | `StackTrace`, `PopResult`; `empty`, `from_entries`, `push`, `pop`, `depth`, `top`, `filter`, `truncate`, `contains` |
| `render` | `render`, `render_entry` - stable outermost-first text |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`stack_trace`):

```noctivue
import @stack_trace
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import entry
import trace
import render
```

## Example

```noctivue
import entry
import trace
import render

fn main():
    match entry::entry("main", "app/main.nv:10"):
        Ok(site):
            let one = trace::push(trace::empty(), site)
            let count = trace::depth(one)
            println("depth: {count}")
            println(render::render(one))
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
depth: 3
top: parse_value at src/parser.nv:118
trace:
#0 main at examples/minimal.nv:15
#1 load_document at src/document.nv:40
#2 parse_value at src/parser.nv:118
filtered:
#0 parse_value at src/parser.nv:118
truncated:
#0 load_document at src/document.nv:40
#1 parse_value at src/parser.nv:118
popped: parse_value
#0 main at examples/minimal.nv:15
#1 load_document at src/document.nv:40
contains parse_value: yes
```

## Semantics

- `Entry.function` is required; `Entry.location` may be empty ("unknown").
  `entry` rejects an empty function name and accepts any location.
- `StackTrace.entries` is **bottom-first**: index 0 is the outermost (oldest)
  call and the last element is the top (most recent, innermost) call.
- `push` adds a new top, `pop` removes and returns the top (`PopResult`), and
  `top` peeks at it. `pop` on an empty trace is an error.
- `depth` is the number of entries.
- `from_entries` validates every entry (non-empty function name) and reports
  the offending index. `push` cannot fail, so it trusts its entry.
- `render` prints the **outermost first** - storage order - one line per entry:
  `#<index> <function> at <location>`, or `#<index> <function>` when the
  location is empty. Numbering is zero-based, contiguous and deterministic, so
  identical traces always render identically. The empty trace renders as `""`.
- `filter(trace, query)` keeps entries whose function name contains `query`
  (substring, case-sensitive); the empty query keeps everything. `contains`
  uses the same rule. Order is preserved and numbering renumbers from `#0`.
- `truncate(trace, max)` keeps the **top** `max` entries - the frames nearest
  the failure - and drops the outermost ones. `max <= 0` is the empty trace; a
  limit at least the depth returns the trace unchanged.

## Tests

    noct test

`tests/entry_test.nv` covers construction, rejection and the matching rule
(`matches`, `text_contains`). `tests/trace_test.nv` covers ordering,
push/pop, empty errors, `from_entries` validation, filter, truncate,
containment and value freshness. `tests/render_test.nv` covers outermost-first
formatting, empty output, location omission, stability and renumbering after
filter/truncate. `tests/smoke_test.nv` checks the package metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh value; a
`StackTrace` never mutates its input. Fallible operations return
`Result<T, String>` with a specific message - an empty function name, an
invalid entry in `from_entries`, or a `pop` on an empty trace are errors, never
silent defaults.

## Limitations

- A trace is call-site data only: nothing captures the running program. Feed it
  from the runtime, `backtrace`, or a panic hook when those are available.
- Locations are opaque strings; no file/line parsing or symbolization happens
  here.
- Matching is a plain case-sensitive substring test on the function name; it
  does not know about namespaces, demangling, or globs.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
