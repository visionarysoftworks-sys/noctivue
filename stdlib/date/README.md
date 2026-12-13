# date

Date - Provide date operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling & Localization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Date { year, month, day }
- parse / render
- weekday()
- add_days(days)
- is_leap_year(year)
- days_in_month(year, month)
- compare
- validate

## Dependencies

Build after: duration.

## Tests

    noct test
