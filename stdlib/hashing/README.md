# hashing

Hashing - Provide hashing using reviewed algorithms and secure defaults; document threat assumptions and include known-answer/security tests.

Priority: **P0 - Launch critical**. Domain: Security, Cryptography & Identity.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- HashAlgorithm (sha256, blake2, fnv)
- hash(data) -> [Int]
- hash_hex(data)
- Hasher (incremental: update / finish)
- constant_time_eq(a, b)
- algorithm_name

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
