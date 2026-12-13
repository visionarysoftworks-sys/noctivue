# instant

Instant - Provide instant operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling & Localization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Instant
- now()
- add(duration) / subtract(duration)
- duration_since(other)
- compare
- is_before / is_after

## Dependencies

Build after: duration, monotonic-clock.

## Tests

    noct test
