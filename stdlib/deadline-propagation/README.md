# deadline-propagation

Propagate absolute deadlines across threads, processes and network hops
automatically.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

A deadline is an *absolute point* on a monotonic tick timeline, not a
duration. Carrying it across a hop lets every layer answer "is there time
left?" against the same origin, and tightening it at each hop means a slow
parent can never be extended by an optimistic child. The package is pure value
arithmetic: it never reads a clock, so callers pass `now` and tests are
deterministic.

## API

### `deadline`

| Item | Signature | Notes |
|---|---|---|
| `Deadline` | `struct { at: Int }` | Absolute tick. |
| `never` | `() -> Deadline` | The largest tick; never expires. |
| `at` | `(Int) -> Result<Deadline, String>` | Rejects negative ticks. |
| `tick` | `(Deadline) -> Int` | The absolute tick. |
| `is_never` | `(Deadline) -> Bool` | True for the top tick. |
| `expired` | `(Deadline, Int) -> Bool` | Inclusive: `now >= at`. |
| `remaining` | `(Deadline, Int) -> Result<Int, String>` | `Err` when `now` is negative or the deadline expired. |
| `min_deadline` | `(Deadline, Deadline) -> Deadline` | The tighter bound. |
| `describe` | `(Deadline) -> String` | `Deadline(at 100)` / `Deadline(never)`. |

### `scope`

| Item | Signature | Notes |
|---|---|---|
| `DeadlineScope` | `struct { scope: Int, deadline: Deadline }` | The documented **value pair**: no mutation, thread it forward. |
| `with_deadline` | `(Int, Deadline) -> DeadlineScope` | Attach a deadline to a scope identity. |
| `scope_of` / `deadline_of` | `(DeadlineScope) -> Int` / `-> Deadline` | Pair accessors. |
| `propagate` | `(Deadline, Deadline, Int) -> Deadline` | Child deadline = `min(parent, child)`; `now` recognizes an expired parent. |
| `sub_timeout` | `(Deadline, Int) -> Result<Deadline, String>` | Checked subtraction; rejects negative durations and underflow. |
| `describe_pair` | `(DeadlineScope) -> String` | `DeadlineScope(3, Deadline(at 100))`. |

## Example

```nv
import deadline
import scope

fn main():
    let parent = deadline::Deadline { at: 1000 }
    let child = deadline::Deadline { at: 750 }
    let effective = scope::propagate(parent, child, 100)
    let shown = deadline::describe(effective)
    println(shown)                  // Deadline(at 750)
```

Run the shipped example from the package root:

```text
noct run examples/minimal.nv
```

## Design notes

- **Absolute, not relative.** A duration would need a shared origin at every
  hop; an absolute tick travels as-is.
- **Tighten only.** `propagate` is `min`, so a child can shorten the budget but
  never extend it. An already-expired parent pins the result to the minimum.
- **Checked arithmetic.** `sub_timeout` rejects a negative duration and an
  underflow below tick zero instead of wrapping; `Int` overflow behavior is not
  a guaranteed wraparound in this language.
- **`never` is a real value.** The top tick is chosen so `remaining` and
  `sub_timeout` stay representable without a special-case sentinel.

## Tests

```text
noct test
```

## Dependencies

None. The deadline/scope pair is deliberately self-contained: a scope is an
opaque `Int` identity so this package never imports the cancellation package.
