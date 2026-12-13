# error-catalog

Error Catalog - Provide the error catalog primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- ErrorDefinition
- code / name / severity / template
- register / lookup
- render(code, args)
- catalog_size
- validate_catalog

## Dependencies

Build after: error-codes.

## Tests

    noct test
