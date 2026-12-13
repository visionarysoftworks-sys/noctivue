# secure-random

Secure Random - Provide secure random using reviewed algorithms and secure defaults; document threat assumptions and include known-answer/security tests.

Priority: **P0 - Launch critical**. Domain: Security, Cryptography & Identity.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- random_bytes(count) -> Result<[Int], String>
- random_int(minimum, maximum)
- fill(buffer)
- EntropySource
- system_source()
- deterministic test source
- entropy errors (unavailable, exhausted)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
