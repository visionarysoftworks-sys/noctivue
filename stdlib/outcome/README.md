# outcome

Outcome - Represent operation completion states including cancellation and partial success.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Outcome<T, E>
- success / failure / cancelled / partial
- is_terminal
- map / map_error
- unwrap_or
- merge
- cancelled(reason)
- describe

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
