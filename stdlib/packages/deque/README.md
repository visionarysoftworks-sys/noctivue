# deque

Double-ended queue of `Int` (`Deque<T>` in the blueprint).

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **implemented** (0.0.1). `noct test` is green and
`examples/minimal.nv` runs.

## Monomorphic by design

Generics are not reliably monomorphised in this toolchain, so this package is
**`Deque` over `Int` only**. The type is a plain value with no hidden global
state; the module carries over to another element type by duplication.

## Representation and value semantics

A deque is one list in logical order with the **front at index 0** and the back
at the end. Every operation returns a fresh deque and never changes its input.

Pops return a carrier struct instead of a tuple (the language has no tuple
destructuring):

- `Popped { value, deque }` - the element and the shortened deque.

## API

| Function | Contract |
| --- | --- |
| `new() -> Deque` | empty deque |
| `from_array(values) -> Deque` | build from a list, first element at the front |
| `push_front(deque, value) -> Deque` / `push_back(deque, value) -> Deque` | add at either end |
| `pop_front(deque) -> Result<Popped, String>` / `pop_back(deque) -> Result<Popped, String>` | remove from either end; error when empty |
| `peek_front(deque) -> Option<Int>` / `peek_back(deque) -> Option<Int>` | look at either end |
| `length(deque) -> Int` / `is_empty(deque) -> Bool` | size |
| `rotate(deque, steps) -> Deque` | rotate left by `steps`; negative rotates right; reduced modulo length |
| `to_array(deque) -> [Int]` | elements front to back |

## Errors

Pops on an empty deque are errors, not sentinels:

    deque: cannot pop_front from an empty deque
    deque: cannot pop_back from an empty deque

Peeks are total and return `None` when the deque is empty.

## Complexity

`length`, `is_empty`, `peek_front`, `peek_back` and `to_array` are O(1).
Because the runtime list is a value, `push_front`, `pop_front`, `push_back`,
`pop_back` and `rotate` rebuild elements and are O(n). That is the cost of
persistent semantics on this runtime and it keeps aliasing out of the API.

## Tests

    noct test

- `tests/deque_test.nv` - both ends, peeks, draining, rotation (both
  directions and modulo), emptiness, error messages and persistence.
- `tests/smoke_test.nv` - the declared capability surface is ordered and
  unique.
