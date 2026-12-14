# result

Friendly combinators over the language's built-in `Result<T, E>` - represent
success or failure with explicit, composable error propagation.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Status

Implemented (0.0.1). `lib/combinators.nv` provides the combinator surface and
`lib/api.nv` keeps the package metadata contract. The original root-level
`result.nv` helper module is tracked user work and is kept intact; it is not
part of the `lib/` barrel.

## Layout

- `lib/combinators.nv` - Result combinators, implemented per scalar payload.
- `lib/api.nv` - package name, priority, and the contract capability list.
- `lib/main.nv` - barrel: re-exports `api` and `combinators`.
- `result.nv` - original monomorphic helpers at the package root (untouched).
- `tests/` - `smoke_test.nv` plus combinator tests for Int, String, and Bool.
- `examples/minimal.nv` - runnable tour of the combinators.

## Public API

Every combinator has `_int`, `_string`, and `_bool` variants. The success
payload varies; the error payload is `String`.

- `map_*` / `map_err_*`
- `and_then_*` / `or_else_*`
- `unwrap_or_*` / `unwrap_or_else_*`
- `ok_*` / `err_*` - convert to `Option`
- `transpose_*` - `Result<Option<T>, String>` to `Option<Result<T, String>>`
- `collect_*` - `[Result<T, String>]` to `Result<[T], String>`, first error wins
- `contains_ok_*` / `contains_err_*`

Callback order follows the existing root helpers: the callback comes first for
`map`, `map_err`, `and_then`, and `or_else`; `unwrap_or` takes the result first
and the fallback second.

## Why monomorphic helpers

Noctivue 0.0.1 does not reliably monomorphise generic functions, so generic
`fn map<T, E>(...)` cannot be depended on. Following the accepted pattern in
`libs/gui/reactive-state/lib/value.nv` (a tagged `StateValue`), the alternative
would be a tagged wrapper enum - but `Result<T, E>` is already a built-in sum
type, and wrapping it would make these helpers useless for ordinary Result
values. Instead each helper is concrete per scalar success type with a
consistent `_int` / `_string` / `_bool` suffix, matching the existing root
module's naming. `Result<T, E>` itself stays the language type, so callers
still use `Ok` / `Err` and pattern matching directly.

`collect_*` builds its output list with `list_append_builtin`, the same
interpreter/typeck builtin the collection helpers in
`stdlib/collections/list.nv` use; it has no native-backend implementation in
this checkout.

## Tests

From this directory:

    noct test

## Example

    noct run examples/minimal.nv
