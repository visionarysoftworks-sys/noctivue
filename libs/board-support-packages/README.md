# board-support-packages

Board Support Packages - Provide board support packages hardware or firmware support with deterministic behavior, constrained-memory options and real-device tests.

Priority: **P2**. Domain: Embedded, Hardware & Edge Computing.
Placement: official library package (registry).

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
