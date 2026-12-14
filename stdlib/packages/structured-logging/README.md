# structured-logging

Structured log events with severity levels, ordered fields, an in-memory
sink, severity filtering and deterministic text/JSON rendering.

Everything here is a plain value: there is no global logger, no hidden sink
and no clock. Timestamps are `Int`s supplied by the caller, so rendered
output is deterministic and tests need no fake time.

Priority: **P0 - Launch critical**. Domain: Observability, Diagnostics & Performance.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

| Module | Contents |
| --- | --- |
| `lib/level.nv` | `Level`, names, ranks, parsing, `at_least` |
| `lib/field.nv` | `Field`, constructor, accessors, equality |
| `lib/event.nv` | `Event`, validated `event`/`event_at`, `with_field`, `validate_event` |
| `lib/sink.nv` | accumulating `Sink`, `LevelCounts`, `count_by_level` |
| `lib/filter.nv` | severity filtering over event lists |
| `lib/render.nv` | `render_text`, escaped `render_json` |
| `lib/api.nv` | package metadata and capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Levels (`level.nv`)

- `Level` - `Trace`, `Debug`, `Info`, `Warn`, `Error` (unit variants used
  bare). Ordered `Trace < Debug < Info < Warn < Error`.
- `level_name(level) -> String` - lowercase canonical name.
- `level_rank(level) -> Int` - `0..4`, the only correct severity order.
- `level_from_name(name) -> Option<Level>` - exact, case-sensitive.
- `at_least(level, minimum) -> Bool`.

### Fields and events

- `Field { key, value: String }` - one ordered key/value pair.
- `field(key, value) -> Field`, `field_key`, `field_value`, `same_field`.
- `Event { level, message, fields, timestamp }`.
- `event(level, message) -> Result<Event, String>` - an empty message is
  `Err`; timestamp is `0` ("unstamped").
- `event_at(level, message, timestamp) -> Result<Event, String>` - explicit
  timestamp.
- `with_field(event, field) -> Event` - appends, preserving order.
- `field_count(event) -> Int`.
- `validate_event(event) -> [String]` - empty message, empty keys and
  duplicate keys for hand-built events; an empty list means valid.

### Sink, counts and filtering

- `Sink { events }`, `new_sink()`, `emit(sink, event) -> Sink`,
  `sink_events`, `sink_length`, `clear`.
- `LevelCounts`, `count_by_level(events) -> LevelCounts`,
  `count_at(counts, level) -> Int`, `counted_total(counts) -> Int`.
- `filter(events, minimum) -> [Event]` - keeps events at least as severe,
  preserving order.

### Rendering (`render.nv`)

- `render_text(event) -> String` - `"[<timestamp>] "` prefix when the
  timestamp is non-zero, then `"<level> <message>"`, then `" key=value"` per
  field. Values are not quoted, so the JSON form is the unambiguous one.
- `render_json(event) -> String` - fixed key order
  `{"level":...,"message":...,"timestamp":...,"fields":{...}}`. Escapes
  `"`, `\`, newline, tab, carriage return and other control characters
  (`\u00XX`); non-ASCII text passes through as UTF-8. Field order is
  preserved.
- `escape_json(text) -> String` - the escaping rule on its own.

## Example

    noct run examples/minimal.nv

```
events: 3 warn: 1 error: 1
-- text --
[1000] info server started
[1001] warn slow request path=/api/users ms=812
[1002] error timeout
-- warn and above, json --
kept: 2
{"level":"warn","message":"slow request","timestamp":1001,"fields":{"path":"/api/users","ms":"812"}}
{"level":"error","message":"timeout","timestamp":1002,"fields":{}}
```

## Dependencies

None beyond the language core. Timestamps are caller-supplied rather than
read from a clock, which keeps the package deterministic and testable.

## Tests

From this directory:

    noct test

The suite covers level names/ranks/parsing/ordering, field equality, event
validation (empty message, empty key, duplicate key), sink accumulation and
counting, filtering, and both renderers including JSON escaping of quotes,
backslashes, newlines, tabs and control characters.
