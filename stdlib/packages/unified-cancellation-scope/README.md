# unified-cancellation-scope

One cancellation scope shared by async tasks, HTTP, database, filesystem and
GUI calls.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

A `CancellationScope` is one cancellation group as plain value data: an
identity, a cancellation flag with the first reason that was recorded, an
optional absolute deadline, and the ids of the children registered under it.
There is no global registry and no hidden mutation - every operation returns
a fresh snapshot that the caller threads forward.

Cancelling a scope covers every registered child. Children are ids *inside*
the group, so one `cancel_all` propagates to all of them, and a scope's
deadline bounds all of its children too.

## API

### `scope`

| Item | Signature | Notes |
|---|---|---|
| `CancellationScope` | `struct { id, cancelled, reason, deadline: Option<Int>, children: [Int] }` | The shared group value. |
| `root_scope` | `(Int) -> Result<CancellationScope, String>` | Rejects a negative id. |
| `child` | `(CancellationScope, Int) -> Result<CancellationScope, String>` | Registers a child id; rejects negative, self and duplicate ids. |
| `cancel_all` | `(CancellationScope, String) -> CancellationScope` | Cancels the group; first reason wins; blank becomes `cancelled`. |
| `is_cancelled` / `reason` | `(CancellationScope) -> Bool` / `-> String` | State accessors. |
| `deadline` | `(CancellationScope) -> Option<Int>` | Absolute tick, if any. |
| `with_deadline` | `(CancellationScope, Int) -> Result<CancellationScope, String>` | Rejects a negative tick. |
| `expired` | `(CancellationScope, Int) -> Bool` | Inclusive boundary; unbounded never expires. |
| `describe` | `(CancellationScope) -> String` | Deterministic one-line form. |
| `contains_int` | `([Int], Int) -> Bool` | Internal helper, exported for the linker. |

### `tree`

| Item | Signature | Notes |
|---|---|---|
| `join` | `(CancellationScope, [Int]) -> Result<(), String>` | `Err` with the reason when cancelled; `Err` for an unregistered id. |
| `scope_count` | `(CancellationScope) -> Int` | The scope itself plus its children. |
| `dispose` | `(CancellationScope) -> CancellationScope` | Drops every child, keeping identity, state and deadline. |
| `child_ids` | `(CancellationScope) -> [Int]` | Registered ids in order. |

## Example

```nv
import scope
import tree

fn main():
    match scope::root_scope(1):
        Ok(root):
            match scope::child(root, 2):
                Ok(registered):
                    let shown = scope::describe(registered)
                    println(shown)                 // Scope(1, active, children=1, ...)
                    let stopped = scope::cancel_all(registered, "shutdown")
                    let ids = tree::child_ids(stopped)
                    match tree::join(stopped, ids):
                        Ok(_): println("joined")
                        Err(e): println("join failed: {e}")
                Err(e):
                    println("child failed: {e}")
        Err(e):
            println("root failed: {e}")
```

Run the shipped example from the package root:

```text
noct run examples/minimal.nv
```

## Design notes

- **Value semantics.** A scope is a snapshot, not a handle to shared memory.
  Two copies with the same `id` name the same logical group; cancellation is a
  transition carried in the value, so an old copy keeps the state it saw.
- **Children are ids.** This keeps the scope flat and comparable, and makes
  `cancel_all` propagation a property of the group rather than a recursive
  walk over live objects.
- **First reason wins.** A later cancel never overwrites an earlier cause, so
  the recorded reason is the one that actually happened first.
- **Explicit disposal.** Noctivue has no destructors; `dispose` is the caller's
  explicit cleanup.
- **Deadline is data.** `with_deadline` records an absolute tick; `expired`
  compares it with an explicit `now`. No clock is read here.

## Tests

```text
noct test
```

## Dependencies

None.
