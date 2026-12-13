# clock

Clock - Provide clock operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.

Priority: **P0 - Launch critical**. Domain: Time, Scheduling & Localization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Clock
- now() -> Instant
- unix_time()
- monotonic_now()
- fake_clock(start)
- advance(duration)
- resolution()

## Dependencies

Build after: instant.

## Tests

    noct test
