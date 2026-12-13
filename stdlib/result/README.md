# result

Result - Represent success or failure with explicit, composable error propagation.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Result<T, E> (language type)
- ok(value) / err(error)
- is_ok / is_err
- map / map_err
- and_then / or_else
- unwrap_or / unwrap_or_else
- ok / err converts
- transpose to Option
- collect a list of results

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
