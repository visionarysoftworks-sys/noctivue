# resource-handle

Resource Handle - Provide the resource handle primitive or service with consistent semantics, useful formatting, and integration with Noctivue diagnostics.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Handle { id, generation }
- new / value / generation
- is_valid(handle, live)
- release / bump generation
- stale_reason

## Dependencies

Build after: identity.

## Tests

    noct test
