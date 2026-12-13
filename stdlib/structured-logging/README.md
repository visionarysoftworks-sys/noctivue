# structured-logging

Structured Logging - Provide structured logging instrumentation with low overhead, configurable sampling, privacy controls and standard export formats.

Priority: **P0 - Launch critical**. Domain: Observability, Diagnostics & Performance.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Level (trace, debug, info, warn, error)
- Event { level, message, fields, timestamp }
- emit / log
- Field(key, value) / with_field
- filter(min_level)
- render_text / render_json
- Sink

## Dependencies

Build after: clock, error-context.

## Tests

    noct test
