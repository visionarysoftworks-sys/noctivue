# outcome

Represent operation completion states, including cancellation and partial
success: an `Outcome` over an `Int` payload and a `String` error.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Status

Implemented (0.0.1). The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

- `lib/value.nv` - the `Outcome` type, constructors, predicates, payload and
  message accessors, and canonical text.
- `lib/combinators.nv` - `map`, `map_error`, `unwrap_or`, `merge`.
- `lib/api.nv` - package name, priority, and the machine-readable surface.
- `lib/main.nv` - barrel; re-exports `api`, `value` and `combinators`.
- `tests/` - value, combinator, barrel and scaffold-contract tests.
- `examples/minimal.nv` - runnable tour.

## Public API

`value`:

- `Outcome` - `Success(Int)` | `Failure(Int, String)` |
  `Cancelled(Int, String)` | `Partial(Int, String)`
- `success(payload) / failure(payload, error) / cancelled(payload, reason) /
  partial(payload, note)`
- `is_success / is_failure / is_cancelled / is_partial`
- `is_terminal` - true for `Success`, `Failure` and `Cancelled`; `Partial`
  is the one non-terminal state
- `payload` - the `Int` carried by every variant
- `message` - `Some` for the error, reason or note; `None` for `Success`
- `describe` - canonical text

`combinators`:

- `map(f, outcome)` - transforms the payload in every variant, preserving
  state and text
- `map_error(f, outcome)` - transforms the error, reason or note,
  preserving state and payload
- `unwrap_or(outcome, fallback)` - the payload of `Success` or `Partial`,
  otherwise the fallback
- `merge(first, second)` - sums the payloads and keeps the most severe
  state with the precedence `Cancelled` > `Failure` > `Partial` > `Success`

The callback comes first and the outcome second, matching `option` and
`result`.

## Why the types are concrete

Noctivue 0.0.1 does not reliably monomorphise generics, and generic enum
constructors keep the bare enum type. `Outcome<T, E>` is therefore fixed to
`Outcome` with an `Int` payload and a `String` error, the stdlib convention
for fallible functions.

`merge` picks the most severe state because a cancelled branch means work
was stopped, a failed branch means it errored, a partial branch produced a
caveat, and success is clean. The payload is summed because it is the
accumulating value of the operation; the text of the winning state comes
from the first argument that carries it. `unwrap_or` keeps a `Partial`
payload because it is a usable partial result.

Values are move-only: every function consumes its `Outcome` and returns a
fresh one.

## Tests

From this directory:

    noct test

## Example

    noct run examples/minimal.nv
