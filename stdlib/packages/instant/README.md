# instant

A point on a monotonic timeline (`Instant { ticks }`, one tick = one
nanosecond) plus the span type its arithmetic uses, with checked add/subtract
and elapsed-time comparison.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling &
Localization. Contract:
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md) ("Instant").

## Modules

| Module | Responsibility |
| --- | --- |
| `instant` | `Instant`, the local `Duration` mirror; `now`, `from_ticks`, `ticks`, `add`, `subtract`, `duration_since`, `compare`, `is_before`, `is_after` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports both namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name `instant`):

```noctivue
import @instant
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import instant
```

## Self-contained by design

Stdlib packages carry no dependencies, so `instant` cannot import the
`duration` or `monotonic-clock` packages. Instead:

- it defines a local `Duration { seconds, nanos }` mirror with the same field
  names, meaning and invariants as `duration::Duration`;
- `now(clock_ticks)` takes a plain `Int` - feed it
  `monotonic_clock::now_ticks(clock)`.

Values cross package boundaries by their fields. Importing `instant` and
`duration` in the same program collides on the type name `Duration` (a known
flat-namespace limitation of the language); import one under an alias or use
the fields directly.

## Example

```noctivue
import instant

fn main():
    let start = instant::now(0)
    let later = instant::from_ticks(1_500_000_000)
    match instant::duration_since(later, start):
        Ok(span):
            let seconds = instant::duration_seconds(span)
            println("elapsed seconds: {seconds}")
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
start: 0 ticks
after 250ms: 250000000 ticks
elapsed: 1s 500000000ns
backwards span rejected: instant is before the earlier reading
compare(start, later): -1
start before later: true
start after later: false
```

## API

### Instant

- `Instant { ticks }` - one reading; one tick is one nanosecond.
- `now(clock_ticks) -> Instant` - wraps a clock reading.
- `from_ticks(count) -> Instant`, `ticks(reading) -> Int`.
- `add(reading, span) -> Result<Instant, String>` - checked overflow.
- `subtract(reading, span) -> Result<Instant, String>` - checked underflow.
- `duration_since(later, earlier) -> Result<Duration, String>` - `Err` when
  `later` is before `earlier` or the difference overflows.
- `compare(a, b) -> Int`, `is_before(a, b) -> Bool`, `is_after(a, b) -> Bool`.
- `max_int() -> Int`, `min_int() -> Int` - the tick bounds.

### Local Duration

- `Duration { seconds, nanos }` - `seconds >= 0`, `0 <= nanos < 1e9`.
- `nanos_per_second() -> Int`, `duration_zero() -> Duration`.
- `duration_from_seconds(seconds)`, `duration_from_nanos(nanos)` -
  `Result<Duration, String>`; reject negative input.
- `duration_seconds(value) -> Int`, `duration_nanos(value) -> Int` - the raw
  fields.
- `duration_to_nanos(value) -> Result<Int, String>` - checked: validates the
  fields and rejects a total that does not fit in `Int`.
- `duration_compare(a, b) -> Int`.

## Semantics

- Ticks are opaque: the origin is whatever the monotonic clock's epoch is,
  and only differences are meaningful.
- A reading may be negative (`from_ticks(-5)`): it is a point before the
  origin. Subtraction can produce one; `duration_since` still refuses a
  reversed pair.
- Every conversion between a `Duration` and ticks is checked; a malformed or
  overflowing span is an error, never a wrapped number.
- `add` and `subtract` leave the input reading untouched and return a fresh
  value.

## Tests

    noct test

`tests/instant_test.nv` covers the local Duration contract, reading
construction, checked add/subtract including overflow and underflow, elapsed
spans (including a reversed and an overflowing pair) and ordering;
`tests/smoke_test.nv` checks the metadata surface.

## Limitations

- No OS clock is read here: the package is pure and deterministic; adapters
  inject readings.
- No timezone or calendar interpretation: a tick is a nanosecond on an
  arbitrary monotonic timeline, not a date.
- The local `Duration` is a mirror, not the `duration` package's nominal
  type: values cross by fields (see above).
