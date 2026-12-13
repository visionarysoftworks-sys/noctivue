# type-names

Type Names - Provide the type names primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- type_name_of(value)
- field_names(value)
- variant_names(value)
- short_name / qualified_name
- is_known(name)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
