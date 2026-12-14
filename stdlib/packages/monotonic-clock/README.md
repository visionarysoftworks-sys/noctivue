# monotonic-clock

A clock reading that never moves backwards: an opaque, non-negative tick
counter whose only meaningful use is the difference between two readings.
Pure value data - no OS call, no sleeping, no globals.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling &
Localization. Contract:
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Monotonic Clock").

## Modules

| Module | Responsibility |
| --- | --- |
| `monotonic_clock` | `MonotonicClock`; construction, elapsed time, resolution, monotonicity, deterministic advance |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports both namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`monotonic_clock`):

```noctivue
import @monotonic_clock
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import monotonic_clock
```

## Example

```noctivue
import monotonic_clock

fn main():
    let start = monotonic_clock::new()
    match monotonic_clock::advance(start, 120):
        Ok(later):
            let ticks = monotonic_clock::now_ticks(later)
            println("after 120 ticks: {ticks}")
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
start ticks: 0
after 120 ticks: 120
elapsed since start: 120
resolution: 1 tick(s)
ticks never decrease: true
backwards rejected: monotonic clock cannot move backwards by -1 ticks
```

## API

- `MonotonicClock { ticks }` - one reading; `ticks >= 0`.
- `max_ticks() -> Int` - the largest `Int`.
- `new() -> MonotonicClock` - the origin, tick 0.
- `from_ticks(ticks) -> Result<MonotonicClock, String>` - a reading at an
  existing count; rejects negative ticks.
- `now_ticks(clock) -> Int` - the count of a reading.
- `elapsed_since(clock, start) -> Int` - ticks since `start`, clamped at 0.
- `resolution() -> Int` - 1 tick.
- `is_monotonic() -> Bool` - always true; documents the guarantee that ticks
  never decrease.
- `advance(clock, delta) -> Result<MonotonicClock, String>` - the
  deterministic test driver; rejects a negative delta or `Int` overflow.

## Semantics

- The epoch is arbitrary. Only differences between readings are meaningful;
  a tick has no wall-clock meaning.
- A reading is immutable. `advance` returns a fresh value and leaves its
  input untouched, so tests can keep the "before" value around.
- Monotonicity is structural: the only way to change a reading is
  `advance`, which refuses to move backwards, so `ticks` never decreases.
- `elapsed_since` clamps at zero. A `start` ahead of the clock can only come
  from a hand-built reading, and reporting 0 is safer than a negative span.
- There is no real clock call in this package. A host adapter reads the OS
  clock and feeds it through `from_ticks`; `resolution` then describes the
  adapter's rounding, while this value type stays exact.

## Tests

    noct test

`tests/clock_test.nv` covers construction, forward-only advance, overflow and
backwards rejection, elapsed time and the monotonic property across a chain
of readings; `tests/smoke_test.nv` checks the metadata surface.

## Limitations

- No wall-clock or calendar interpretation: see the `clock`, `instant` and
  `date` packages for those.
- No OS time source is called, by design: the language's only time builtin is
  a VM-only monotonic millisecond reading, and this package stays portable
  and deterministic. Adapters inject real readings.
- Tick units are whatever the adapter says; this package treats them as
  opaque and only compares and subtracts them.
