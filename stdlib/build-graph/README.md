# build-graph

Build Graph - Provide build graph tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.

Priority: **P1 - Launch differentiator**. Domain: Developer Tools, Build & Package Ecosystem.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- BuildGraph
- add_node / add_edge
- topological_order
- detect_cycles
- dependents / dependencies
- node_count
- render

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
