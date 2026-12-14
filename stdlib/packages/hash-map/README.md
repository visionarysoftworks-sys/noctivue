# hash-map

Hash map from `String` keys to `Int` values with open addressing
(`HashMap<K, V>` in the blueprint).

Priority: **P2 - Post-launch / specialist**. Domain: Collections & Data Structures.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

Status: **implemented** (0.0.1). `noct test` is green and
`examples/minimal.nv` runs.

## Monomorphic by design

Generics are not reliably monomorphised in this toolchain, so this package is
**`HashMap` from `String` to `Int` only**. The same table logic carries over
to other key/value types by duplication. The package is self-contained: it
imports no other stdlib package.

## Hash: local FNV-1a 32

`lib/hash.nv` implements the documented stable hash (algorithm id
`fnv1a32`):

- offset basis `2166136261`, prime `16777619`
- `h = ((h XOR byte) * prime) mod 2^32` per byte
- ASCII chars contribute their UTF-8 byte; non-ASCII chars contribute `0xFE`
  plus a code point range bucket (the language has no `Char -> Int`), so some
  non-ASCII keys collide by design.

The state stays below `2^32` and the largest intermediate is below `2^56`, so
the arithmetic is exact in a signed 64-bit `Int` without bitwise operators
(XOR is done bit by bit). This is not cryptography.

## Table layout

A map is a flat list of slots, each empty or holding the cached hash, key and
value. A key lives at `hash % capacity`; collisions probe linearly
(`index + 1 mod capacity`). The table starts at 8 slots and doubles when an
insert would exceed a 75% load factor; a rebuild reinserts every entry.

There are no tombstones: `remove` rebuilds the table at the same capacity from
the surviving entries, so probe chains never accumulate deleted markers.

## Value semantics

A map is a plain value: every operation returns a fresh map and never changes
its input. `remove` returns a carrier struct instead of a tuple (the language
has no tuple destructuring):

- `Removed { value, map }`

Iteration (`keys`, `values`, `entries`) walks slots in order: deterministic
for a given operation history, but **not** insertion order, and not part of
the contract.

## API

| Function | Contract |
| --- | --- |
| `new() -> HashMap` | empty map at the default capacity (8) |
| `with_capacity(capacity) -> HashMap` | empty map; requests below 8 clamp to 8 |
| `default_capacity() -> Int` | 8 |
| `insert(map, key, value) -> HashMap` | insert or replace, growing at 75% load |
| `get(map, key) -> Option<Int>` | value or `None` |
| `contains_key(map, key) -> Bool` | membership |
| `remove(map, key) -> Option<Removed>` | value plus the shortened map |
| `length(map) -> Int` / `is_empty(map) -> Bool` / `capacity(map) -> Int` | size |
| `keys(map) -> [String]` / `values(map) -> [Int]` / `entries(map) -> [Entry]` | iteration |
| `clear(map) -> HashMap` | drop every entry, keep the capacity |
| `collisions(map) -> CollisionStats` | probe statistics |

`CollisionStats` reports `capacity`, `length`, `colliding_keys` (entries away
from their ideal bucket), `total_probe_distance`, `max_probe_distance` and
`load_percent`.

## Errors

Every operation is total: lookups and removals of absent keys return `None`.
There is no sentinel value, and the empty key `""` is a valid key.

## Complexity

Average O(1) for `insert`, `get`, `contains_key` and `remove` (worst O(n));
O(1) for `length`, `is_empty` and `capacity`; O(n) for `keys`, `values`,
`entries`, `collisions` and `clear`.

## Tests

    noct test

- `tests/hash_test.nv` - known-answer FNV-1a 32 vectors, determinism, byte
  masking, char encoding and range.
- `tests/map_test.nv` - insert/replace, lookup, deletion, growth past the
  default capacity, iteration, clearing, collision statistics, the empty key
  and persistence.
- `tests/smoke_test.nv` - the declared capability surface is ordered and
  unique.
