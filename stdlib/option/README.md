# option

Friendly combinators over the language's built-in `Option<T>` - represent a
value that may be absent without sentinel values.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Status

Implemented (0.0.1). `lib/combinators.nv` provides the combinator surface and
`lib/api.nv` keeps the package metadata contract. The original root-level
`option.nv` helper module is tracked user work and is kept intact; it is not
part of the `lib/` barrel.

## Layout

- `lib/combinators.nv` - Option combinators, implemented per scalar payload.
- `lib/api.nv` - package name, priority, and the contract capability list.
- `lib/main.nv` - barrel: re-exports `api` and `combinators`.
- `option.nv` - original monomorphic helpers at the package root (untouched).
- `tests/` - `smoke_test.nv` plus combinator tests for Int, String, and Bool.
- `examples/minimal.nv` - runnable tour of the combinators.

## Public API

Every combinator has `_int`, `_string`, and `_bool` variants.

- `map_*` / `map_or_*`
- `and_then_*` / `or_else_*`
- `filter_*`
- `ok_or_*` / `ok_or_else_*`
- `unwrap_or_*` / `unwrap_or_else_*`
- `zip_*` - returns `Option<IntPair | StringPair | BoolPair>`
- `flatten_*`
- `transpose_*` - `Option<Result<T, String>>` to `Result<Option<T>, String>`
- `contains_*`
- `to_list_*` / `iter_*` - zero-or-one element list

Callback order follows the existing root helpers: the callback comes first for
`map`, `and_then`, and `filter`; `unwrap_or` takes the option first and the
fallback second.

## Why monomorphic helpers

Noctivue 0.0.1 does not reliably monomorphise generic functions, so generic
`fn map<T>(...)` cannot be depended on. Following the accepted pattern in
`libs/gui/reactive-state/lib/value.nv` (a tagged `StateValue`), the alternative
would be a tagged wrapper enum - but `Option<T>` is already a built-in sum
type, and wrapping it would make these helpers useless for ordinary Option
values. Instead each helper is concrete per scalar type with a consistent
`_int` / `_string` / `_bool` suffix, matching the existing root module's
naming. `Option<T>` itself stays the language type, so callers still use
`Some` / `None` and pattern matching directly.

## Tests

From this directory:

    noct test

## Example

    noct run examples/minimal.nv
