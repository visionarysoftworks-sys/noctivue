# shared-mutation-linter

Shared Mutation Linter - Lint for aliasing bugs such as shared mutable defaults and unintended reference sharing.

Priority: **P1**. Domain: Language Pain-Point Fixes.
Placement: official library package (registry).

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
