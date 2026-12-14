# cancellation_token

Cooperative cancellation values for Noctivue.

A `CancellationToken` carries an identity (`id`), a flag (`cancelled`) and the
first `reason` it was cancelled with. Tokens are **shared by value**: there is
no hidden global source, no heap object and no callback registry - every
operation returns a fresh token, and old copies keep the state they were given.
That makes cancellation deterministic to test and safe to pass across scopes.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Cancellation Token").

## Modules

| Module | Responsibility |
| --- | --- |
| `lib/token.nv` | `CancellationToken`; `token`, `cancel`, `is_cancelled`, `reason`, `describe` |
| `lib/scope.nv` | `child`, `link`, `reset`, `throw_if_cancelled` |
| `lib/api.nv` | package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | barrel (`export *`) |

## API

### Value (`token.nv`)

- `CancellationToken { id: Int, cancelled: Bool, reason: String }`
- `token(id) -> Result<CancellationToken, String>` - an active token. A
  negative id is rejected; ids are caller-owned and not checked for
  uniqueness.
- `cancel(token, reason) -> Result<CancellationToken, String>` - idempotent.
  The **first reason wins**: cancelling an already-cancelled token returns it
  unchanged and ignores the new reason. A blank reason is rejected on an
  active token.
- `is_cancelled(token) -> Bool`
- `reason(token) -> String` - the stored reason, or `""` while active.
- `describe(token) -> String` - `"token 3: active"` or
  `"token 3: cancelled (timeout)"`.

### Derived tokens (`scope.nv`)

- `child(parent, id) -> Result<CancellationToken, String>` - a child with its
  own id. A cancelled parent yields an already-cancelled child carrying the
  same reason; an active parent yields a fresh active child. Negative ids are
  rejected.
- `link(parent, child) -> CancellationToken` - a cancelled parent cancels an
  active child with the parent's reason. An already-cancelled child keeps its
  own reason (linking never overwrites a reason), and an active parent leaves
  the child untouched.
- `reset(token) -> CancellationToken` - a **new epoch**: same id, active,
  no reason. It does not revive the old value; holders of the previous token
  keep its cancelled state.
- `throw_if_cancelled(token) -> Result<(), String>` - `Ok(())` while active,
  the cancellation reason as `Err` once cancelled.

## Example

```nv
import token
import scope

fn main():
    match token::token(1):
        Ok(parent):
            match token::cancel(parent, "shutdown"):
                Ok(cancelled):
                    match scope::child(cancelled, 2):
                        Ok(child):
                            let shown = token::describe(child)
                            println(shown)
                            match scope::throw_if_cancelled(child):
                                Ok(_): println("not cancelled")
                                Err(e): println("cancelled: {e}")
                        Err(e): println(e)
                Err(e): println(e)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
parent:            token 1: active
parent cancelled:  token 1: cancelled (shutdown)
child inherits:    token 2: cancelled (shutdown)
linked:            token 2: cancelled (shutdown)
reset epoch:       token 2: active
linked throws:     shutdown
epoch:             does not throw
```

## Semantics

- Tokens are **values**, not shared mutable state. `cancel` returns a new
  token; a caller that keeps the old value still sees it as active. Thread the
  returned token forward to share the cancellation.
- `cancel` is idempotent and first-reason-wins. A second cancellation is a
  no-op, even with a different reason.
- A blank (empty or whitespace-only) reason is rejected on an active token:
  cancellation without a cause loses diagnostics.
- `child` inherits cancellation at creation: a cancelled parent produces a
  cancelled child with the same reason.
- `link` propagates a parent's cancellation to an active child only; it never
  rewrites an existing reason.
- `reset` starts a new epoch that shares the id but not the state.
- `throw_if_cancelled` is the check in function shape: `Ok(())` or
  `Err(reason)`.

## Tests

    noct test

`tests/token_test.nv` covers construction and id validation, the lifecycle,
first-reason-wins idempotence, blank-reason rejection and description.
`tests/scope_test.nv` covers child inheritance, link rules, epoch reset and
`throw_if_cancelled`. `tests/barrel_test.nv` checks the `main` barrel and
`tests/smoke_test.nv` checks the package metadata surface.

## Limitations

- There is no cancellation **source** with registered callbacks in this
  package; it is the token value only. The `cancellation` package builds
  sources, callback registration and linked scopes on top of it.
- Because tokens are values, cancelling one copy does not update another.
  Concurrent code must pass the latest token explicitly (or through the
  future `cancellation` source) rather than rely on aliasing.
- Ids are caller-owned: nothing prevents two unrelated tokens from sharing an
  id. Use distinct ids per logical token.
