# build-info

Build Info - Provide the build info primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- BuildInfo
- package_name / package_version
- commit / target
- provenance
- current
- describe
- fields

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
