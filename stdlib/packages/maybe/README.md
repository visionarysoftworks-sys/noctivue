# maybe

Optional-value operations and safe defaulting helpers: a sentinel-friendly
`Maybe` over `Int` and `String`.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Status

Implemented (0.0.1). The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

- `lib/value.nv` - the `Maybe` type, constructors, predicates, `Option`
  conversions, sentinel conversions, and canonical text.
- `lib/combinators.nv` - `map_int`, `map_string`, `and_then_int`,
  `and_then_string`, `or_else`, `coalesce_int`, `coalesce_string`.
- `lib/api.nv` - package name, priority, and the machine-readable surface.
- `lib/main.nv` - barrel; re-exports `api`, `value` and `combinators`.
- `tests/` - value, combinator, barrel and scaffold-contract tests.
- `examples/minimal.nv` - runnable tour.

## Public API

`value`:

- `Maybe` - `Nothing` | `SomeInt(Int)` | `SomeString(String)`
- `some_int / none_int / some_string / none_string`
- `is_some / is_none / kind`
- `to_option_int / to_option_string` - the typed projection; the other
  payload form is `None`
- `from_option_int / from_option_string`
- `from_sentinel_int(value, sentinel) / from_sentinel_string(value, sentinel)`
  - a value equal to the sentinel is absent
- `to_sentinel_int(maybe, sentinel) / to_sentinel_string(maybe, sentinel)`
  - the present payload, or the sentinel
- `describe`

`combinators`:

- `map_int(f, maybe) / map_string(f, maybe)`
- `and_then_int(f, maybe) / and_then_string(f, maybe)`
- `or_else(first, second)` - payload-agnostic: keeps whichever form is
  present
- `coalesce_int(maybe, fallback) / coalesce_string(maybe, fallback)`

The callback comes first and the maybe value second, matching `option` and
`result`.

## Why one concrete Maybe

Noctivue 0.0.1 does not reliably monomorphise generics, and generic enum
constructors keep the bare enum type. `Maybe<T>` is therefore one concrete
enum carrying the two scalar payloads the foundation needs. `map_int` and
`and_then_int` read the `Int` projection only - a present `String` is
treated as absent, exactly like composing with `to_option_int` /
`from_option_int` - and the `String` variants are the mirror. `or_else` is
payload-agnostic because it never inspects the payload.

Unit variants are declared `Nothing()` and used bare, per the language
convention. Values are move-only: every function consumes its `Maybe` and
returns a fresh one.

## Tests

From this directory:

    noct test

## Example

    noct run examples/minimal.nv
