# cancellation

Cancellation - Provide cancellation primitives with explicit cancellation, fairness, memory-ordering and shutdown semantics.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- CancellationSource / CancellationToken
- cancel / is_cancelled
- child token
- throw_if_cancelled
- reason
- register callback
- linked scopes

## Dependencies

Build after: cancellation-token.

## Tests

    noct test
