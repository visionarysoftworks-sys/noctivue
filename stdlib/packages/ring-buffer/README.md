# ring-buffer

Fixed-capacity ring (circular) buffer of `Int` (`RingBuffer<T>` in the
blueprint).

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **implemented** (0.0.1). `noct test` is green and
`examples/minimal.nv` runs.

## Monomorphic by design

Generics are not reliably monomorphised in this toolchain, so this package is
**`RingBuffer` over `Int` only**. The type is a plain value with no hidden
global state.

## Semantics

- The capacity is fixed at construction and must be **positive**:
  `new(capacity)` returns `Err` for 0 or a negative value.
- `push` appends at the newest end. When the buffer is already full it
  **discards the oldest element first**, so the length never exceeds the
  capacity.
- Elements are stored in logical order, oldest first. `pop` removes the
  oldest, `peek` looks at the oldest, and `oldest` / `newest` address both
  ends explicitly.
- Every operation returns a fresh buffer and never changes its input. `pop`
  returns a carrier struct (`Popped { value, buffer }`) because the language
  has no tuple destructuring.

## API

| Function | Contract |
| --- | --- |
| `new(capacity) -> Result<RingBuffer, String>` | rejects a non-positive capacity |
| `capacity(buffer) -> Int` | fixed maximum |
| `push(buffer, value) -> RingBuffer` | append, overwriting the oldest when full |
| `pop(buffer) -> Option<Popped>` | remove the oldest; `None` when empty |
| `peek(buffer) -> Option<Int>` | the oldest element; `None` when empty |
| `oldest(buffer) -> Option<Int>` / `newest(buffer) -> Option<Int>` | either end |
| `length(buffer) -> Int` | stored elements |
| `is_full(buffer) -> Bool` / `is_empty(buffer) -> Bool` | state |
| `to_array(buffer) -> [Int]` | oldest to newest |

## Errors

`new` is the only fallible constructor:

    ring-buffer: capacity must be positive, got 0

`pop`, `peek`, `oldest` and `newest` are total and report emptiness with
`None`.

## Complexity

`capacity`, `length`, `is_full`, `is_empty`, `peek`, `oldest` and `newest`
are O(1). `push`, `pop` and `to_array` are O(n) rebuilds because the runtime
list is a value; this is the cost of persistent semantics on this runtime.

## Tests

    noct test

- `tests/ring_buffer_test.nv` - capacity validation, fill/overwrite,
  wraparound ordering, pops, peeks, fullness and persistence.
- `tests/smoke_test.nv` - the declared capability surface is ordered and
  unique.
