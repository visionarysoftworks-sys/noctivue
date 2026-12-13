# json

JSON - Encode, decode, validate or transform json data with streaming support, resource limits and compatibility tests.

Priority: **P0 - Launch critical**. Domain: Serialization, Schemas & Data Formats.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Value (null, bool, number, string, array, object)
- parse(text)
- stringify(value)
- object(fields) / array(items)
- get(value, key)
- index(value, i)
- ParseError { offset, message }
- validate(value)

## Dependencies

Build after: error-context.

## Tests

    noct test
