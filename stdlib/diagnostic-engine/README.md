# diagnostic-engine

Diagnostic Engine - Create structured compiler and runtime diagnostics with source spans and fix suggestions.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Severity (error, warning, note, help)
- Diagnostic
- code / message / span / labels / notes / fixes
- emit
- render_text / render_json
- filter_by_severity
- count_by_severity

## Dependencies

Build after: error-codes, source-span, source-map.

## Tests

    noct test
