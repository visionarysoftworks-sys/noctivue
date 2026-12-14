# date

A proleptic-Gregorian civil date - `Date { year, month, day }` - with a
validating constructor, canonical `YYYY-MM-DD` parsing/rendering, weekday,
and day arithmetic that normalizes across months, years and leap days. Pure
value data: no clock, timezone or I/O.

Priority: **P2 - Post-launch / specialist**. Domain: Time, Scheduling &
Localization. Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Date").

## Modules

| Module | Responsibility |
| --- | --- |
| `date` | `Date`; construction/validation, leap years, month lengths, parse/render, weekday, add_days, comparison |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports both namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name `date`):

```noctivue
import @date
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import date
```

## Example

```noctivue
import date

fn main():
    match date::parse("2024-02-29"):
        Ok(value):
            let shown = date::render(value)
            let name = date::weekday_name(value)
            println("{shown} is a {name}")
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
parsed: 2024-02-28 (Wednesday)
2023-02-29 rejected: date day must be in 1..28 for 2023-2, got 29
one day later: 2024-01-01 (Monday)
sixty days later: 2024-02-29 (Thursday)
365 days earlier: 2022-12-31 (Saturday)
2024 is a leap year: true; February has 29 days
compare 2024-01-01 vs 2024-12-31: -1
```

## API

- `Date { year, month, day }` - a civil date.
- `min_year() -> Int` (1), `max_year() -> Int` (9999).
- `max_int() -> Int`, `min_int() -> Int` - the `Int` bounds.
- `is_leap_year(year) -> Bool` - proleptic Gregorian rule.
- `days_in_month(year, month) -> Int` - 0 for a month outside `1..=12`.
- `new(year, month, day) -> Result<Date, String>` - validates year, month
  and day.
- `validate(value) -> Bool` - true for a supported calendar date.
- `parse(text) -> Result<Date, String>` - exact `YYYY-MM-DD`, ASCII only,
  validated.
- `render(value) -> String` - zero-padded `YYYY-MM-DD`, the inverse of
  `parse`.
- `pad(value, width) -> String` - zero-padding helper.
- `days_from_civil(value) -> Int`, `civil_from_days(days) -> Date` - the
  documented Hinnant civil-day pair; `min_day()`, `max_day()` are its
  supported bounds.
- `weekday(value) -> Int` - `0 = Sunday .. 6 = Saturday`.
- `weekday_name(value) -> String` - English name.
- `add_days(value, days) -> Result<Date, String>` - `days` may be negative;
  checked and re-validated.
- `compare(a, b) -> Int`, `equals(a, b) -> Bool`.

## Semantics

- The supported range is `0001-01-01 ..= 9999-12-31`. Four-digit years keep
  `render`/`parse` a round trip, and the range check lives in `new`, so
  every `Date` from the public constructors is valid.
- `parse` requires exactly ten ASCII characters in `YYYY-MM-DD` form; any
  other spelling is an error, and the parsed fields are validated, so
  `2023-02-29` never silently rolls to March 1.
- `add_days` is Hinnant's civil-day conversion: the date becomes a day
  number, the offset is range-checked, and the number becomes a date again.
  Months, years and leap days normalize automatically; a result outside the
  supported range is an error, not a wrapped year.
- `weekday` derives from the same day count. 1970-01-01 was a Thursday, so
  `(days + 4) mod 7` gives `0 = Sunday .. 6 = Saturday`, with the remainder
  normalized for dates before 1970.
- `compare` orders by year, then month, then day.

## Tests

    noct test

`tests/calendar_test.nv` covers leap years, month lengths, construction and
validation; `tests/text_test.nv` covers parsing, rejected spellings,
rendering and known weekdays; `tests/arithmetic_test.nv` covers `add_days`
across months/years/leap days, bounds, a 400-day render/parse walk and
comparison; `tests/smoke_test.nv` checks the metadata surface.

## Limitations

- No time of day and no timezone: a Date is one civil day on the proleptic
  Gregorian calendar. See `clock` for Unix seconds.
- Years are limited to four digits (`1..=9999`) so the canonical text form
  is unambiguous.
- No locale: weekday names are English and there is no date formatting
  pattern language.
- `String.length` counts UTF-8 bytes while indexing counts characters;
  `parse` rejects non-ASCII up front so every index is unambiguous.
