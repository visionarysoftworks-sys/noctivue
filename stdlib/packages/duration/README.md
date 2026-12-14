# duration

A non-negative span of time as whole seconds plus nanoseconds, with checked
arithmetic, comparison and millisecond/second projections. Pure value data:
no clock reads, no globals, no hidden state.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling &
Localization. Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Duration").

## Modules

| Module | Responsibility |
| --- | --- |
| `duration` | `Duration`; constructors, checked arithmetic, saturation, comparison, projections |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports both namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name `duration`):

```noctivue
import @duration
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import duration
```

## Example

```noctivue
import duration

fn main():
    match duration::from_millis(1500):
        Ok(span):
            let shown = duration::describe(span)
            println(shown)
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
1.5s: 1s 500000000ns (1500 ms)
250ms: 0s 250000000ns (250 ms)
sum: 1s 750000000ns (1750 ms)
250ms * 3: 0s 750000000ns (750 ms)
1.5s vs 250ms compares as 1
subtraction rejected: duration subtraction would be negative: 0s - 1s
saturated: 9223372036s 999999999ns (9223372036999 ms)
```

## API

- `Duration { seconds, nanos }` - `seconds >= 0` and
  `0 <= nanos <= 999_999_999`.
- `nanos_per_second() -> Int` - `1_000_000_000`.
- `max_seconds() -> Int` - `9_223_372_036`, the largest second count whose
  millisecond rendering still fits in `Int`.
- `max_int() -> Int` - the largest `Int`.
- `zero() -> Duration`, `max_duration() -> Duration`.
- `from_seconds(seconds)`, `from_millis(millis)`, `from_nanos(nanos)` -
  `Result<Duration, String>`; reject negative input and values above the
  representable maximum.
- `add(a, b)`, `subtract(a, b)`, `multiply(value, factor)` -
  `Result<Duration, String>`; checked, never wrapping.
- `saturating_add(a, b) -> Duration` - clamps to `max_duration`.
- `compare(a, b) -> Int` - `-1`, `0`, `1`; `equals(a, b) -> Bool`.
- `as_millis(value) -> Int`, `as_seconds(value) -> Int` - truncating
  projections; both are total for every value this package can build.
- `is_zero(value) -> Bool`, `describe(value) -> String`.

## Semantics

- A Duration is exactly `seconds + nanos / 1e9`. Constructors normalize the
  fields: `from_millis(1500)` is `{ seconds: 1, nanos: 500_000_000 }`, never
  `{ seconds: 0, nanos: 1_500_000_000 }`.
- `add` carries nanoseconds into seconds. It errors when the sum exceeds
  `max_duration`; it never wraps.
- `subtract` errors when the right side is larger: a Duration cannot be
  negative.
- `multiply` takes a non-negative factor. The factor is split by `1e9`
  before multiplying so no intermediate product can overflow, then the
  final second count is checked against `max_seconds`.
- `saturating_add` is `add` clamped to `max_duration` - the only operation
  that loses information, and only on overflow.
- `as_seconds` and `as_millis` truncate toward zero (there is no rounding
  mode); the remainder is still available in the fields.

## Tests

    noct test

`tests/construction_test.nv` covers the field invariant, normalization and
rejected inputs; `tests/arithmetic_test.nv` covers carry/borrow, checked
overflow, saturation, ordering and projections; `tests/smoke_test.nv` checks
the metadata surface.

## Limitations

- There is no wall-clock or calendar meaning here: a Duration is a length,
  not a date. See the `clock`, `instant` and `date` packages for readings.
- The representable maximum is bounded so `as_millis` cannot overflow; a
  caller that needs an unbounded span must compose smaller values or use
  its own representation.
- `Int` overflow in this language is not a guaranteed wraparound, which is
  exactly why every fallible operation checks its bounds before doing the
  arithmetic.
