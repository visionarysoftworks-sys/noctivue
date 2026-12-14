# cancellation

Cancellation sources and tokens for Noctivue.

A `CancellationSource` is the cancellation origin - an identity, a flag and
the first reason - and a `CancellationToken` is the read side derived from it,
carrying the callback ids registered against it. Everything is a **value**:
there is no global registry, no heap object and no aliasing. `cancel` returns
an updated source/token pair, and old copies keep the state they were given, so
cancellation is deterministic to test and safe to pass across scopes.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Cancellation").

## Modules

| Module | Responsibility |
| --- | --- |
| `lib/source.nv` | `CancellationSource`; `source`, `cancel_source`, `is_source_cancelled`, `source_reason`, `child`, `link`, `describe_source` |
| `lib/token.nv` | `CancellationToken`, `CancelPair`; `token`, `cancel`, `cancel_with`, `is_cancelled`, `reason`, `throw_if_cancelled`, `register`, `callback_ids`, `has_callback`, `describe_token`, `describe_pair` |
| `lib/api.nv` | package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | barrel (`export *`) |

## API

### The source (`source.nv`)

- `CancellationSource { id: Int, cancelled: Bool, reason: String }`
- `source(id) -> Result<CancellationSource, String>` - an active source. A
  negative id is rejected; ids are caller-owned and not checked for
  uniqueness.
- `cancel_source(src, reason) -> Result<CancellationSource, String>` -
  idempotent and **first reason wins**. A blank reason is rejected on an
  active source.
- `is_source_cancelled(src) -> Bool`
- `source_reason(src) -> String` - the stored reason, or `""` while active.
- `child(parent, id) -> Result<CancellationSource, String>` - a child scope
  with its own id. A cancelled parent yields an already-cancelled child with
  the same reason; an active parent yields an active child. Negative ids are
  rejected.
- `link(parent, child) -> CancellationSource` - a cancelled parent cancels an
  active child with the parent's reason. An already-cancelled child keeps its
  own reason, and an active parent leaves the child untouched.
- `describe_source(src) -> String` - `source 3: active` or
  `source 3: cancelled (timeout)`.

### The token (`token.nv`)

- `CancellationToken { source_id: Int, cancelled: Bool, reason: String, callbacks: [Int] }`
- `CancelPair { source: CancellationSource, token: CancellationToken }`
- `token(src) -> CancellationToken` - the read side of a source, with no
  callbacks.
- `cancel(src) -> CancelPair` - cancels with the default reason `"cancelled"`
  and returns the updated pair.
- `cancel_with(src, reason) -> Result<CancelPair, String>` - cancels with an
  explicit reason. A blank reason on an active source is an error; an already
  cancelled source keeps its first reason and succeeds.
- `is_cancelled(token) -> Bool`, `reason(token) -> String`
- `throw_if_cancelled(token) -> Result<(), String>` - `Ok(())` while active,
  the reason as `Err` once cancelled.
- `register(token, callback_id) -> CancellationToken` - registers a callback
  id. A negative or duplicate id is a no-op; ids keep registration order.
- `callback_ids(token) -> [Int]`, `has_callback(token, callback_id) -> Bool`
- `describe_token(token) -> String` - `token 3: active` or
  `token 3: cancelled (timeout)`.
- `describe_pair(pair) -> String` - source and token rendered together.

## Example

```nv
import source
import token

fn main():
    match source::source(1):
        Ok(src):
            let pair = token::cancel(src)
            println(token::describe_pair(pair))
        Err(e):
            println("source failed: {e}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
parent:        source 1: active
callbacks:     2
cancelled:     source 1: cancelled (cancelled) -> token 1: cancelled (cancelled)
child:         token 2: cancelled (cancelled)
child throws:  cancelled
linked:        source 1: cancelled (cancelled)
```

## Semantics

- **Values, not shared state.** Cancelling one copy does not update another.
  Thread the returned pair forward to share the cancellation.
- **First reason wins.** Once cancelled, a source keeps the reason it was
  first cancelled with; later cancellations are no-ops.
- **Blank reasons are rejected** on an active source: cancellation without a
  cause loses diagnostics.
- **Children inherit at creation.** `child` copies a parent's cancelled state
  and reason; `link` propagates later and never overwrites a child's own
  reason.
- **Callbacks are ids, not functions.** `register` records an identifier that
  an adapter maps to a real callback; the value model never invokes anything.
- **`register` uses `list_append_builtin`**, which is available to the
  interpreter and type checker but not to every native backend (see
  `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).

## Tests

    noct test

- `tests/source_test.nv` - creation, id validation, cancellation,
  first-reason-wins, blank reasons, children and links.
- `tests/token_test.nv` - derivation, checks, callback registration and
  description.
- `tests/pair_test.nv` - `cancel` / `cancel_with` pairs and reason precedence.
- `tests/barrel_test.nv` - the `main` barrel forwards both namespaces.
- `tests/smoke_test.nv` - package metadata surface.

## Limitations

- This package models cancellation as values; it does not interrupt running
  code. Adapters check `is_cancelled` / `throw_if_cancelled` cooperatively.
- Callback ids are opaque integers: no callback is stored or invoked here.
- Ids are caller-owned: two unrelated sources may share an id. Use distinct
  ids per logical scope.
