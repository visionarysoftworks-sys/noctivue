# resource-budgets

Resource Budgets - Enforce memory, CPU-time, task, recursion and payload budgets per scope.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Budget { memory, time, handles }
- consume / release
- remaining
- exceeded
- with_budget
- snapshot
- reserve / try_reserve

## Dependencies

Build after: duration, resource-handle.

## Tests

    noct test
