# hashing

Reviewed hash algorithms with a uniform byte-list interface, incremental
hashing and known-answer tests.

Two algorithms ship today:

| Algorithm | Kind | Digest | Use |
| --- | --- | --- | --- |
| `Sha256` | cryptographic | 32 bytes | integrity, content addressing, signatures with a separate key scheme |
| `Fnv1a64` | non-cryptographic | 8 bytes | checksums, cache keys, tests |

`Sha256` is a correct FIPS 180-4 implementation. `Fnv1a64` is **not**
cryptography and must never be used for passwords, signatures or
authentication.

Priority: **P0 - Launch critical**. Domain: Security, Cryptography & Identity.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

| Module | Contents |
| --- | --- |
| `lib/algorithm.nv` | `HashAlgorithm` (`Sha256`, `Fnv1a64`), name and parse |
| `lib/sha256.nv` | SHA-256 compression, schedule, padding |
| `lib/fnv.nv` | FNV-1a 64 over two 32-bit limbs |
| `lib/hash.nv` | one-shot dispatch: `hash`, `hash_hex` |
| `lib/hasher.nv` | incremental `Hasher`: `update`, `finish` |
| `lib/constant_time.nv` | `constant_time_eq` |
| `lib/hex.nv` | lowercase hex rendering |
| `lib/text.nv` | ASCII string to byte list |
| `lib/bits.nv` | internal 32-bit helpers (not public API) |
| `lib/api.nv` | package metadata and capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Algorithms (`algorithm.nv`)

- `HashAlgorithm` - `Sha256` or `Fnv1a64`; unit variants are used bare.
- `algorithm_name(algo) -> String` - `"sha256"` / `"fnv1a64"`.
- `algorithm_from_name(name) -> Option<HashAlgorithm>` - exact, case-sensitive.

### One-shot (`hash.nv`)

- `hash(algo, bytes: [Int]) -> [Int]` - the digest as bytes, most
  significant first. Each input element is reduced to its low byte.
- `hash_hex(algo, bytes) -> String` - lowercase hex: 64 digits for SHA-256,
  16 for FNV-1a 64.

### Incremental (`hasher.nv`)

- `Hasher { algorithm, data }` - a plain value; `update` returns a new one.
- `new_hasher(algo) -> Hasher`.
- `update(hasher, bytes) -> Hasher` - feeds more bytes.
- `pending(hasher) -> Int` - bytes fed so far.
- `finish(hasher) -> [Int]` / `finish_hex(hasher) -> String` - the digest of
  everything fed. Incremental and one-shot agree by construction.

### Comparison and rendering

- `constant_time_eq(a, b) -> Bool` - equal length and equal low bytes,
  visiting every byte on a content mismatch instead of returning early.
  Unequal lengths return `false` immediately (length is not secret).
  **Source-level property only**: the interpreter and managed runtime can
  still leak timing; this is not a hardware constant-time guarantee.
- `to_hex(bytes) -> String` - two lowercase digits per byte.
- `ascii_bytes(text) -> Result<[Int], String>` - ASCII only; non-ASCII input
  is an error (encode UTF-8 yourself).

## SHA-256 without bitwise operators

The language has no bitwise operators and does not guarantee wrapping `Int`
overflow, so words are `Int` values kept in `[0, 2^32)`:

- addition is `(a + b) % 2^32`;
- XOR, AND and NOT are computed bit by bit with division and modulo;
- rotates are `(low * 2^(32-n) + high) % 2^32`.

Every intermediate stays below `2^35`, so the implementation is exact on
the 64-bit native backend and the wider interpreter. The trade-off is speed:
this is a correctness-first implementation, documented rather than hidden.

## Known-answer vectors

Hard-coded in [`tests/vectors_test.nv`](tests/vectors_test.nv):

| input | SHA-256 |
| --- | --- |
| `""` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `"abc"` | `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad` |
| NIST 56-byte | `248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1` |

| input | FNV-1a 64 |
| --- | --- |
| `""` | `cbf29ce484222325` |
| `"a"` | `af63dc4c8601ec8c` |
| `"foobar"` | `85944171f73967e8` |

Padding boundaries (56 and 64 bytes) are pinned too.

## Example

    noct run examples/minimal.nv

```
algorithms: sha256, fnv1a64
sha256 empty: e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
sha256 abc: ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
fnv empty: cbf29ce484222325
fnv abc: e71fa2190541574b
```

## Dependencies

None beyond the language core.

## Tests

From this directory:

    noct test

The suite pins the published SHA-256 vectors (empty, `"abc"`, the NIST
56-byte message, a multi-block message, padding boundaries), canonical
FNV-1a vectors, digest sizes, incremental/one-shot agreement, constant-time
comparison properties and hex rendering.
