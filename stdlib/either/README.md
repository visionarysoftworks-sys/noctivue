# either

Either - Represent a value that can be one of two typed alternatives.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Either<L, R>
- left(value) / right(value)
- is_left / is_right
- map_left / map_right
- fold(left_fn, right_fn)
- swap
- unwrap_left / unwrap_right

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
