# async-core

Async Core - Provide async core primitives with explicit cancellation, fairness, memory-ordering and shutdown semantics.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Task<T>
- Executor
- spawn / join / await
- yield_now / sleep(duration)
- block_on
- cancel a task
- task state (pending, running, done, cancelled)

## Dependencies

Build after: cancellation, duration.

## Tests

    noct test
