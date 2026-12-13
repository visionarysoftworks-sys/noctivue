# deadline-propagation

Deadline Propagation - Propagate absolute deadlines across threads, processes and network hops automatically.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Deadline
- expired(deadline)
- remaining(deadline)
- with_deadline(scope, deadline)
- propagate(parent, child)
- sub_timeout(deadline, duration)

## Dependencies

Build after: instant, duration, unified-cancellation-scope.

## Tests

    noct test
