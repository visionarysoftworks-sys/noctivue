# unified-cancellation-scope

Unified Cancellation Scope - One cancellation scope shared by async tasks, HTTP, database, filesystem and GUI calls.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- CancellationScope
- child()
- cancel_all()
- deadline
- is_cancelled / reason
- join(children)
- scope_count
- dispose

## Dependencies

Build after: cancellation.

## Tests

    noct test
