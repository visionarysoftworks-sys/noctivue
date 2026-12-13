# mutex

Mutex - Provide mutex primitives with explicit cancellation, fairness, memory-ordering and shutdown semantics.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Mutex<T>
- lock / try_lock
- Guard (unlock on close)
- is_locked
- poisoned after panic
- lock_timeout

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
