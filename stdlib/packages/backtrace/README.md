# backtrace

Backtrace - Capture and symbolize call stacks for debugging and crash reports.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **implemented (0.0.1)**. All primitives are real modules, tested, with a
runnable example. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## What it does

The runtime has **no automatic frame capture**. This package is the data model
for a backtrace that a caller builds explicitly - from an interpreter hook, a
panic handler, or a crash reporter - and then renders or trims.

A `Frame` is `{ symbol, file, line }` with these invariants:

- `symbol` is non-empty;
- `line` is positive (1-based);
- `file` may be empty when the source location is unknown.

A `Backtrace` is an ordered list of frames, **innermost first**: index 0 is
where the failure happened, the last element is the outermost caller.

## API

Two namespaces plus package metadata, all exposed through the `main` barrel:

`frame`:

| Function | Contract |
| --- | --- |
| `frame(symbol, file, line)` | `Result<Frame, String>`; rejects an empty symbol or a non-positive line |
| `validate(value)` | `Result<Frame, String>`; re-checks a hand-built frame |
| `is_valid(value)` | `Bool` |
| `describe(value)` | `"symbol at file:line"` |

`backtrace`:

| Function | Contract |
| --- | --- |
| `empty()` | the empty backtrace |
| `capture(frames)` | builds a backtrace, validating each frame; invalid frames are skipped |
| `push(backtrace, frame)` | `Result<Backtrace, String>`; appends an outermost frame |
| `depth(backtrace)` | number of frames |
| `frames(backtrace)` | the frame list, innermost first |
| `render(backtrace)` | stable `"#0 symbol at file:line"` lines, joined by `"\n"`, no trailing newline; `""` when empty |
| `truncate(backtrace, max)` | keeps at most `max` innermost frames; `max <= 0` gives the empty backtrace |
| `dropped_count(backtrace, max)` | how many frames `truncate` would drop |
| `contains_symbol(backtrace, symbol)` | exact-match search over frame symbols |

## Example

```nv
import frame
import backtrace

match frame::frame("load_config", "src/config.nv", 42):
    Ok(inner):
        let values = [inner]
        let stack = backtrace::capture(values)
        println(backtrace::render(stack))
    Err(e):
        println("invalid frame: {e}")
```

The full example is [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Behavior notes

- `capture` cannot fail - it is total - so it **skips** frames that violate the
  invariants instead of returning an error. `frame` and `push` report the
  rejection message when you need one.
- `render` and `truncate` preserve the stored order. Truncation drops the
  outermost frames because the innermost ones are closest to the bug.
- Every operation returns a fresh value; nothing mutates its input.
- `push`, `capture` and `truncate` build lists with `list_append_builtin`, which
  the interpreter implements but native backends do not yet (see
  [`docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`](../../../docs/LANGUAGE_DISCOVERED_LIMITATIONS.md)).

## Dependencies

None beyond the language core. The package is self-contained: no path, git or
registry dependency.

## Tests

    noct test

Four suites: `smoke_test`, `frame_test`, `backtrace_test`, `barrel_test`.
