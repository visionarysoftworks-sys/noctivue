# either

Represent a value that can be one of two typed alternatives. This package
implements `Either<L, R>` over the scalar pair used by the foundation: `Int`
on the left, `String` on the right.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Status

Implemented (0.0.1). The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

- `lib/value.nv` - the `Either` and `SwappedEither` types, the symmetric
  constructors, predicates, checked projections, and canonical text.
- `lib/combinators.nv` - `map_left_int`, `map_right_string`, the two folds,
  and `swap`.
- `lib/api.nv` - package name, priority, and the machine-readable surface.
- `lib/main.nv` - barrel; re-exports `api`, `value` and `combinators`.
- `tests/` - value, combinator, barrel and scaffold-contract tests.
- `examples/minimal.nv` - runnable tour.

## Public API

`value`:

- `Either` - `Left(Int)` | `Right(String)`
- `SwappedEither` - `SwappedLeft(String)` | `SwappedRight(Int)`
- `left_int(value) / right_string(value)` - the two symmetric constructors
- `is_left / is_right`
- `unwrap_left(either) -> Result<Int, String>` - the left `Int`, or the right
  `String` as the error
- `unwrap_right(either) -> Result<String, Int>` - the mirror: the right
  `String`, or the left `Int` as the error
- `is_swapped_left / is_swapped_right`
- `unwrap_swapped_left / unwrap_swapped_right`
- `describe / describe_swapped`

`combinators`:

- `map_left_int(f, either) / map_right_string(f, either)` - the callback
  comes first, matching `option` and `result`
- `fold_int_string(left_fn, right_fn, either) -> Int`
- `fold_int_string_text(left_fn, right_fn, either) -> String`
- `swap(either) -> SwappedEither`

## Why the types are concrete

Noctivue 0.0.1 does not reliably monomorphise generics, and generic enum
constructors in particular keep the bare enum type instead of the
instantiated one. The blueprint's `Either<L, R>` is therefore fixed to
`Either<Int, String>`, with `_int` / `_string` suffixes on every operation
that depends on a payload type.

`swap` is the operation whose type genuinely changes shape: swapping
`Either<Int, String>` must produce `Either<String, Int>`. Since that is a
different concrete type, it is spelled `SwappedEither` with its own mirrored
accessors rather than pretending the payload types are preserved. The
blueprint's generic `fold` is likewise split into an `Int` and a `String`
instantiation (`fold_int_string`, `fold_int_string_text`).

Enum values are move-only: accessors consume the value and return fresh
ones, so build a new value for each check.

## Tests

From this directory:

    noct test

## Example

    noct run examples/minimal.nv
