# monotonic-clock

Monotonic Clock - Provide monotonic clock operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling & Localization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- MonotonicClock
- now_ticks()
- elapsed_since(start)
- resolution()
- is_monotonic

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
