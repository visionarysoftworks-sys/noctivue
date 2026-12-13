# source-map

Source Map - Provide the source map primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Mapping { generated, original }
- add_mapping / lookup
- origin_of(generated)
- entries
- compose
- render

## Dependencies

Build after: source-span.

## Tests

    noct test
