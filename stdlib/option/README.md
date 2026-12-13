# option

Option - Represent a value that may be absent without sentinel values.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Option<T> (language type)
- some(value) / none()
- is_some / is_none
- map / map_or
- and_then / or_else
- filter
- unwrap_or / expect
- ok_or / ok_or_else
- zip / flatten
- transpose to Result

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
