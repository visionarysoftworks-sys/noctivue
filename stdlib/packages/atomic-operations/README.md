# atomic_operations

Modeled atomic values for Noctivue.

`AtomicInt` and `AtomicBool` are plain value cells: an operation reads the
cell, computes a result, and returns a **fresh** cell. There is no shared
memory, no cache coherence and no reordering in this package - it is a
**semantics model**, not hardware atomics. The model exists so the rules of an
atomic API (what `fetch_add` reports, when `compare_exchange` swaps, what
`swap` returns) can be written, tested and shared portably; a native adapter
that uses real atomics must preserve these rules and apply the memory ordering
that `MemoryOrder` names.

Priority: **P2 - Post-launch / specialist**. Domain: Concurrency, Async &
Parallelism. Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Atomic Operations").

## Modules

| Module | Responsibility |
| --- | --- |
| `lib/atomic.nv` | `AtomicInt`, `AtomicBool`, `ExchangeResult`, `BoolExchangeResult`, `FetchResult`; `load`, `store`, `fetch_add`, `fetch_sub`, `compare_exchange`, `swap`, `equals`, `describe` |
| `lib/order.nv` | `MemoryOrder` (`Relaxed`, `Acquire`, `Release`, `SeqCst`); `order_name`, `order_rank`, `default_order`, `describe_order` |
| `lib/api.nv` | package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | barrel (`export *`) |

## API

### Integer cells (`atomic.nv`)

- `AtomicInt { value: Int }`
- `atomic_int(initial) -> AtomicInt`
- `load(cell) -> Int`
- `store(cell, value) -> AtomicInt` - returns the updated cell; the input is
  unchanged.
- `fetch_add(cell, delta) -> FetchResult { previous, value }` - the previous
  value and the updated cell.
- `fetch_sub(cell, delta) -> FetchResult`
- `compare_exchange(cell, expected, next) -> ExchangeResult { swapped, previous, value }`
  - swaps only when the cell holds `expected`. On success `previous ==
  expected`; on failure `previous` is the value actually observed and `value`
  is the unchanged cell.
- `swap(cell, next) -> ExchangeResult` - unconditional exchange; `swapped` is
  always true and `previous` is the old value.
- `equals(a, b) -> Bool`, `describe(cell) -> String`

### Boolean cells (`atomic.nv`)

The flat module namespace does not allow two `load` functions, so boolean
operations carry a `_bool` suffix:

- `AtomicBool { value: Bool }`
- `atomic_bool(initial) -> AtomicBool`
- `load_bool`, `store_bool`, `compare_exchange_bool`, `swap_bool`
- `equals_bool(a, b) -> Bool`, `describe_bool(cell) -> String`

### Memory ordering (`order.nv`)

- `MemoryOrder` - `Relaxed()`, `Acquire()`, `Release()`, `SeqCst()` (declared
  with parentheses, used bare).
- `order_name(mode) -> String` - `"relaxed"`, `"acquire"`, `"release"`,
  `"seq_cst"`.
- `order_rank(mode) -> Int` - 0..3, weakest first (a documentation aid: only
  `SeqCst` is strictly stronger than both `Acquire` and `Release`).
- `default_order() -> MemoryOrder` - `SeqCst`.
- `describe_order(mode) -> String` - `"MemoryOrder(seq_cst)"`.

## Example

```nv
import atomic
import order

fn main():
    let cell = atomic::atomic_int(5)
    let won = atomic::compare_exchange(cell, 5, 6)
    println("swapped: {won.swapped}")
    println("now:     {atomic::load(won.value)}")
    let ordering = order::order_name(order::default_order())
    println("ordering: {ordering}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
counter after 3 adds: 30
exchange matched:     true (saw 5)
stale exchange:       false (saw 6)
published:            true
default ordering:     seq_cst
relaxed:              MemoryOrder(relaxed)
```

## Semantics

- **Values, not shared state.** Every operation returns a fresh cell; a caller
  that keeps the old value still sees the old value. Thread the returned cell
  forward to model a shared location.
- **Sequential consistency.** All operations behave as if executed in one
  total order. `MemoryOrder` is vocabulary for an adapter, not a switch.
- **Compare-and-exchange is strong.** It fails whenever the observed value
  differs from `expected`, and reports the observed value either way.
- **Arithmetic is signed 64-bit `Int`.** Overflow is not modeled as
  two's-complement wraparound (the language does not guarantee it); keep
  values in range.

## Tests

    noct test

- `tests/atomic_int_test.nv` - load/store, fetch arithmetic, successful and
  failing exchanges, swap, equality, description.
- `tests/atomic_bool_test.nv` - the boolean counterparts.
- `tests/order_test.nv` - names, ranks, default and description.
- `tests/barrel_test.nv` - the `main` barrel forwards both namespaces.
- `tests/smoke_test.nv` - package metadata surface.

## Limitations

- This package does **not** provide hardware atomics, fences, or real
  cross-thread synchronization. See the module docs in `lib/atomic.nv`.
- `AtomicInt` / `AtomicBool` are single-field structs; there is no generic
  `Atomic<T>` and no atomic reference type.
- `fetch_add` / `fetch_sub` do not detect overflow.
