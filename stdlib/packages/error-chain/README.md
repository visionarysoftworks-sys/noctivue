# error_chain

An ordered chain of error layers with a root cause, plus stable rendering.
`ErrorChain` preserves nested causes while `render` produces concise,
user-facing text. It is pure value data: no I/O, no globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Error Chain").

## Modules

| Module | Responsibility |
| --- | --- |
| `chain` | `ErrorLayer`, `ErrorChain`; `empty`, `push`, `pop`, `length`, `is_empty`, `root_cause`, `outermost`, `contexts`, `find_code`, `truncate` |
| `render` | `render_layer`, `render`, `render_inline` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all three namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`error_chain`):

```noctivue
import @error_chain
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import chain
import render
```

## Order

`ErrorChain.layers` runs from the **root cause outwards**:

- index `0` is the deepest failure - the root cause;
- every later layer is a context that wraps the one before it;
- the last index is the **outermost** layer: the most recent context, and the
  one a caller sees first.

Build a chain from the inside out: push the root cause first, then each
context as it unwinds.

```noctivue
let root = push_or_panic(chain::empty(), "disk full", "E_IO")
let cache = push_or_panic(root, "writing cache", "E_CACHE")
let document = push_or_panic(cache, "saving document", "E_DOC")
// document.layers == [disk full, writing cache, saving document]
```

## Public API

- `empty() -> ErrorChain` - no layers.
- `push(chain, message, code) -> Result<ErrorChain, String>` - append an
  outermost layer. Rejects an empty `message`; `code` may be empty.
- `pop(chain) -> Result<ErrorChain, String>` - remove the outermost layer;
  errors when the chain is empty.
- `length(chain) -> Int` / `is_empty(chain) -> Bool`.
- `root_cause(chain) -> Option<ErrorLayer>` - index `0`.
- `outermost(chain) -> Option<ErrorLayer>` - the last layer.
- `contexts(chain) -> [ErrorLayer]` - every layer after the root cause, in
  chain order (inner to outer).
- `find_code(chain, code) -> Option<Int>` - index of the first layer with
  that code, searching from the root outwards. With duplicate codes the
  innermost (lowest) index wins.
- `truncate(chain, max_layers) -> ErrorChain` - at most `max_layers` layers
  (see below).
- `render(chain) -> String` - multi-line report.
- `render_inline(chain) -> String` - one-line report.
- `render_layer(layer) -> String` - `"[CODE] message"`, or `"message"` when
  the code is empty.

## Rendering

`render` prints the outermost layer first, then each cause inward, ending at
the root cause - the conventional `caused by` report:

```text
[E_DOC] saving document
caused by: [E_CACHE] writing cache
caused by: [E_IO] disk full
```

`render_inline` uses the same outermost-first order joined with `" <- "`
(read `A <- B` as "A was caused by B"):

```text
[E_DOC] saving document <- [E_CACHE] writing cache <- [E_IO] disk full
```

Both return `""` for the empty chain. Output is deterministic: the same chain
always renders the same text.

## Truncation

`truncate` keeps the root cause and the most recent layers, including the
outermost; middle layers are dropped:

- `max_layers <= 0` - the empty chain;
- `max_layers == 1` - only the root cause;
- `max_layers >= length` - every layer, unchanged;
- otherwise - the root cause, followed by the last `max_layers - 1` layers.

For a five-layer chain truncated to three, the result is
`[root, c3, c4]`: `c1` and `c2` are dropped.

## Example

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
layers: 3
root cause: disk full (E_IO)
outermost: saving document (E_DOC)
render:
[E_DOC] saving document
caused by: [E_CACHE] writing cache
caused by: [E_IO] disk full
inline:
[E_DOC] saving document <- [E_CACHE] writing cache <- [E_IO] disk full
truncated layers: 2
[E_DOC] saving document
caused by: [E_IO] disk full
```

## Tests

    noct test

`tests/chain_test.nv` covers ordering, push/pop, empty-chain errors,
truncation, code lookup, duplicate codes, and render stability.
`tests/barrel_test.nv` checks the `lib/main.nv` barrel namespaces.
`tests/smoke_test.nv` checks the package metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh chain;
`list_append_builtin` preserves its source list, so passing a chain to a
function never mutates the caller's value. Fallible operations return
`Result<ErrorChain, String>` with a specific message: pushing an empty
message and popping an empty chain are errors, never silent no-ops.

## Limitations

- A layer holds only `message` and `code`: there is no span, severity, or
  structured metadata. Pair it with `error-context`/`diagnostic-engine` when
  more detail is needed.
- `pop` returns only the shortened chain; the removed layer is not returned.
  Read `outermost` first when the popped layer is needed.
- `truncate` has no marker for dropped layers: the rendered output does not
  say "N layers omitted". Render before truncating when the full count
  matters.
- Chain growth uses `list_append_builtin`; the package therefore depends on
  that builtin being available in the target runtime.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
