# backtrace

Backtrace - Capture and symbolize call stacks for debugging and crash reports.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Frame { symbol, file, line }
- capture
- frames
- depth
- render
- truncate(max)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
