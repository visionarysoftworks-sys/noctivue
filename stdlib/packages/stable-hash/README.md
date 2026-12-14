# stable-hash

Deterministic FNV-1a 64-bit hashing for cache keys, lockfile-ish identity and
tests. This is **not cryptography** and must never be used for passwords,
signatures or authentication.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Algorithm

Algorithm id: `fnv1a64` ([`fnv::algorithm_id`](lib/fnv.nv)).

FNV-1a 64 processes a byte stream:

- offset basis: `0xcbf29ce484222325`
- prime: `0x100000001b3`
- for each byte `b`: `hash = (hash XOR b) * prime mod 2^64`

The 64-bit state is held as two 32-bit limbs and every operation is bounded
(16-bit limb products; the prime applied as `lo * 0x1b3 + (hi * 0x1b3 +
lo * 0x100) * 2^32`), because `Int` overflow is not guaranteed to wrap. The
intermediates stay below `2^42`, so results are exact on the 64-bit native
backend and on the wider interpreter.

## Stability guarantee

For a fixed algorithm id the input-to-pattern mapping is frozen. Changing the
offset basis, the prime, the `hash_int` byte order, the `hash_string` char
encoding, or the `combine`/`hash_list` folds is a breaking change and must
bump `algorithm_id`. The known-answer vectors are hard-coded in
[`tests/vectors_test.nv`](tests/vectors_test.nv) so such a change fails
loudly:

| input      | hex                |
|------------|--------------------|
| `""`       | `cbf29ce484222325` |
| `"a"`      | `af63dc4c8601ec8c` |
| `"foobar"` | `85944171f73967e8` |

## API

`fnv`:

- `algorithm_id() -> String` / `algorithm_name() -> String` - `"fnv1a64"`.
- `hash_bytes(bytes: [Int]) -> Int` - FNV-1a 64 over the bytes; each element
  is reduced to its low byte (floor modulo 256).
- `hash_string(text: String) -> Int` - FNV-1a 64 over the documented char
  encoding.
- `hash_int(value: Int) -> Int` - the 8 low bytes of the two's-complement
  representation, least significant byte first.
- `combine(a: Int, b: Int) -> Int` - order-sensitive mix: FNV-1a over the 16
  bytes of `a` then `b`. `combine(a, b) != combine(b, a)` in general.
- `hash_list(values: [Int]) -> Int` - `empty_hash()` folded with
  `combine(h, hash_int(v))` in order. `hash_list([]) == empty_hash()`.
- `empty_hash() -> Int` - the offset basis, equal to `hash_bytes([])`.
- `equals(a: Int, b: Int) -> Bool` - pattern equality.

`hex`:

- `to_hex(hash: Int) -> String` - exactly 16 lowercase hex digits of the
  unsigned 64-bit pattern.

`api`: package metadata and `capabilities()`.

## Int representation

A hash is the 64-bit pattern stored in a signed `Int` (two's complement), so
a pattern with the top bit set is negative. That is a storage detail:
`to_hex` always renders the unsigned pattern, and `equals` compares patterns.

## String encoding

ASCII (U+0000..U+007F) contributes exactly its UTF-8 byte, so ASCII strings
match the canonical FNV-1a vectors. The language has no `Char -> Int`
conversion, so a non-ASCII char contributes `0xFE` followed by a code point
range bucket (powers of two between U+0080 and U+10FFFF); chars in one bucket
collide. The encoding is deterministic and locale-independent.

## Usage

```noctivue
import fnv
import hex

let key = fnv::combine(fnv::hash_string("user:42"), fnv::hash_int(7))
println(hex::to_hex(key))
```

See [`examples/minimal.nv`](examples/minimal.nv).

## Dependencies

None beyond the language core.

## Tests

From this directory:

    noct test
