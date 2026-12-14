# array-list

Growable, indexable sequence of `Int`: the stdlib foundation dynamic array
(`ArrayList<T>` in the blueprint).

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **implemented** (0.0.1). `noct test` is green and
`examples/minimal.nv` runs.

## Monomorphic by design

The language does not reliably monomorphise generic functions, so this package
is **`ArrayList` over `Int` only** (as allowed by the task contract). There is
no `ArrayList<T>`: the same module would be duplicated per element type. The
type is a plain value with no hidden global state.

## Value semantics

Every operation returns a fresh list and never changes its input. Operations
that both produce a value and shorten the list return a carrier struct instead
of a tuple (the language has no tuple destructuring):

- `pop(list) -> Option<Removed>` - `Removed { value, list }`
- `remove(list, index) -> Result<Removed, String>`

## API

| Function | Contract |
| --- | --- |
| `new() -> ArrayList` | empty list, capacity 0 |
| `with_capacity(capacity) -> ArrayList` | empty list with the hint; negatives clamp to 0 |
| `push(list, value) -> ArrayList` | append; capacity doubles when full |
| `pop(list) -> Option<Removed>` | remove the last element |
| `get(list, index) -> Option<Int>` | `None` for a negative or out-of-range index |
| `set(list, index, value) -> Result<ArrayList, String>` | replace; errors out of range |
| `insert(list, index, value) -> Result<ArrayList, String>` | `index == length` appends |
| `remove(list, index) -> Result<Removed, String>` | errors out of range |
| `length(list) -> Int` / `capacity(list) -> Int` | size / tracked capacity |
| `is_empty(list) -> Bool` | `length == 0` |
| `reserve(list, additional) -> ArrayList` | capacity at least `length + additional` |
| `shrink(list) -> ArrayList` | capacity becomes `length` |
| `slice(list, start, end) -> Result<[Int], String>` | `start..end`; errors on an invalid range |
| `to_array(list) -> [Int]` | the elements as a plain array |
| `clear(list) -> ArrayList` | drop every element, keep the capacity |

## Capacity

`capacity` is the list's tracked logical capacity, not an observable property
of the runtime list. `push` doubles it when full (starting at 1), `reserve`
raises it, `shrink` drops it to the length, and `clear` keeps it, so
`capacity >= length` always holds.

## Errors

`get` and `pop` are total and use `None`. `set`, `insert`, `remove` and `slice`
return `Err` naming the operation, the index and the length, for example:

    array-list: set index 9 is out of range for length 3

Negative indexes are always invalid; `insert` also accepts `index == length`.

## Complexity

`length`, `capacity`, `get`, `set`, `reserve`, `shrink` and `clear` are O(1).
Because the runtime list is a value, `push`, `pop`, `insert`, `remove`,
`slice` and `to_array` rebuild the kept elements and are O(n). This is the cost
of persistent semantics on this runtime, and it keeps aliasing out of the API.

## Tests

    noct test

- `tests/array_list_test.nv` - construction, growth, indexing, structural
  edits, slicing, capacity management, error messages and persistence.
- `tests/smoke_test.nv` - the declared capability surface is ordered and unique.
