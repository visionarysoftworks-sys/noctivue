# hash-set

Hash set of `String` values with open addressing (`HashSet<T>` in the
blueprint).

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **implemented** (0.0.1). `noct test` is green and
`examples/minimal.nv` runs.

## Monomorphic and self-contained

Generics are not reliably monomorphised in this toolchain, so this package is
**`HashSet` over `String` only**. It implements its own table logic and its
own documented hash (`lib/hash.nv`, FNV-1a 32, algorithm id `fnv1a32`) and
imports no sibling stdlib package.

## Table layout

A set is a flat list of slots, each empty or holding the cached hash and the
element. An element lives at `hash % capacity`; collisions probe linearly
(`index + 1 mod capacity`). The table starts at 8 slots and doubles when an
insert would exceed a 75% load factor.

Deletion rebuilds the table at the same capacity from the surviving elements
(no tombstones), so probe chains never accumulate deleted markers.

`to_array` walks slots in order: deterministic for a given operation history,
but not insertion order, and not part of the contract.

## Value semantics

A set is a plain value: every operation returns a fresh set and never changes
its input. `insert` of an existing element and `remove` of an absent one are
no-ops; there is no sentinel value. The empty string `""` is a valid element.

## API

| Function | Contract |
| --- | --- |
| `new() -> HashSet` | empty set at the default capacity (8) |
| `with_capacity(capacity) -> HashSet` | empty set; requests below 8 clamp to 8 |
| `default_capacity() -> Int` | 8 |
| `from_array(values) -> HashSet` | build from a list, dropping duplicates |
| `insert(set, value) -> HashSet` | add; existing elements are a no-op |
| `remove(set, value) -> HashSet` | drop; absent elements are a no-op |
| `contains(set, value) -> Bool` | membership |
| `length(set) -> Int` / `is_empty(set) -> Bool` / `capacity(set) -> Int` | size |
| `union(a, b) -> HashSet` | elements of either |
| `intersection(a, b) -> HashSet` | elements of both |
| `difference(a, b) -> HashSet` | elements of `a` not in `b` |
| `is_subset(a, b) -> Bool` | every element of `a` is in `b` |
| `to_array(set) -> [String]` | every element, in slot order |

## Hash

FNV-1a 32: offset basis `2166136261`, prime `16777619`,
`h = ((h XOR byte) * prime) mod 2^32`. ASCII chars contribute their UTF-8
byte; non-ASCII chars contribute `0xFE` plus a code point range bucket (no
`Char -> Int` in the language), so some non-ASCII elements collide by design.
XOR is computed bit by bit because there are no bitwise operators. This is
not cryptography.

## Errors

Every operation is total: membership is a plain `Bool` and removals of
absent elements return the set unchanged.

## Complexity

Average O(1) for `insert`, `contains` and `remove` (worst O(n)); O(1) for
`length`, `is_empty` and `capacity`; set algebra and `to_array` are O(n) to
O(n * m) depending on the operation.

## Tests

    noct test

- `tests/hash_test.nv` - known-answer FNV-1a 32 vectors, determinism, byte
  masking, char encoding and range.
- `tests/set_test.nv` - membership, idempotent insert/remove, growth,
  union/intersection/difference, subset checks, the empty string and
  persistence.
- `tests/smoke_test.nv` - the declared capability surface is ordered and
  unique.
