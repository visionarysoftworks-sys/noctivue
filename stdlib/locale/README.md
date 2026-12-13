# locale

Locale - Support locale with Unicode-aware behavior, locale correctness and explicit handling of malformed or unsupported input.

Priority: **P0 - Launch critical**. Domain: Text, Unicode & Internationalization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Locale { language, script, region }
- parse / render
- default_locale()
- language_name / region_name
- format_number / format_date (explicit locale)
- is_valid(tag)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
