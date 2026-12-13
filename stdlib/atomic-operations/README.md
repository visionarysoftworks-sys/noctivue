# atomic-operations

Atomic Operations - Provide atomic operations primitives with explicit cancellation, fairness, memory-ordering and shutdown semantics.

Priority: **P2 - Post-launch / specialist**. Domain: Concurrency, Async & Parallelism.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- AtomicInt / AtomicBool
- load / store
- fetch_add / fetch_sub
- compare_exchange
- swap
- MemoryOrder (relaxed, acquire, release, seq_cst)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
