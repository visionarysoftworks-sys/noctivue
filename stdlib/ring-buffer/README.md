# ring-buffer

Ring Buffer - Implement ring buffer with documented complexity, iteration guarantees, memory behavior and safe handling of invalid inputs.

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- RingBuffer<T>
- new(capacity)
- push (overwrites oldest)
- pop / peek
- length / is_full
- oldest / newest
- to_array

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
