# clock

A deterministic, injectable clock value: monotonic nanosecond ticks plus Unix
whole seconds, with a fake clock and a span-based `advance` for tests. Pure
value data - nothing here reads the machine.

Priority: **P0 - Launch critical**. Domain: Time, Scheduling & Localization.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Clock").

## Modules

| Module | Responsibility |
| --- | --- |
| `clock` | `Clock`, the local `Duration` mirror; sources, readings, `advance`, resolution |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports both namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name `clock`):

```noctivue
import @clock
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import clock
```

## Where time comes from

This language has **no wall-clock builtin**. Its only time builtin is a
VM-only monotonic millisecond reading (`time_mono_ms_builtin`), which is not
portable to native builds and is not a Unix time. So:

- `system_clock()` returns the documented deterministic value source
  `Clock { now_ticks: 0, unix_seconds: 0 }`;
- a host adapter injects real time by constructing a `Clock` from its OS
  readings, or by starting at `fake_clock(start)` and calling `advance`.

Nothing in this package reads the machine, so tests and examples are
reproducible byte for byte.

## Example

```noctivue
import clock

fn main():
    let start = clock::fake_clock(1_700_000_000)
    match clock::duration_from_seconds(2):
        Ok(span):
            match clock::advance(start, span):
                Ok(later):
                    let seconds = clock::unix_time(later)
                    println("unix seconds: {seconds}")
                Err(e):
                    println(e)
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
system_clock: ticks=0 unix=0
fake_clock: ticks=0 unix=1700000000
after 1.5s: ticks=1500000000 unix=1700000001
after 250ms: ticks=250000000 unix=1700000000
resolution: 1 ns
invalid span rejected: duration nanos must be in 0..999999999, got -1
```

## API

### Clock

- `Clock { now_ticks, unix_seconds }` - one snapshot.
- `system_clock() -> Clock` - the documented deterministic source
  (`0, 0`); adapters inject real time.
- `fake_clock(start_unix_seconds) -> Clock` - ticks 0, Unix time `start`.
- `now_ticks(reading) -> Int`, `unix_time(reading) -> Int`.
- `resolution() -> Int` - 1 nanosecond for the monotonic reading;
  `unix_time` is whole seconds by contract.
- `advance(reading, span) -> Result<Clock, String>` - checked: adds the span
  in nanoseconds to `now_ticks` and its whole seconds to `unix_seconds`.

### Local Duration

- `Duration { seconds, nanos }` - `seconds >= 0`, `0 <= nanos < 1e9`.
- `nanos_per_second() -> Int`, `duration_zero() -> Duration`.
- `duration_from_seconds(seconds)`, `duration_from_nanos(nanos)` -
  `Result<Duration, String>`; reject negative input.
- `duration_to_nanos(value) -> Result<Int, String>` - validates the fields
  and rejects a total that does not fit in `Int`.

## Semantics

- One tick is one nanosecond. `unix_seconds` is whole seconds, so a
  sub-second `advance` moves only `now_ticks`; a 1.5 s advance moves
  `unix_seconds` by 1.
- `advance` is checked: an invalid span or an `Int` overflow on either
  reading is an `Err`, never a wrapped value.
- A Clock is immutable: `advance` returns a fresh value and leaves the input
  unchanged.
- `fake_clock` accepts negative Unix seconds (times before 1970).

## Tests

    noct test

`tests/clock_test.nv` covers the deterministic system source, fake clocks,
whole- and sub-second advancing, overflow and invalid-span rejection, the
local Duration conversion and resolution; `tests/smoke_test.nv` checks the
metadata surface.

## Limitations

- No OS clock is read: real time requires an adapter (see above).
- No timezone or calendar conversion: `unix_seconds` is a raw Unix count; see
  the `date` package for civil dates.
- The local `Duration` is a mirror of `duration::Duration`, not the same
  nominal type: stdlib packages are dependency-free, so values cross by
  fields. Importing `clock` and `duration` in one program collides on the type
  name (a known flat-namespace limitation).
