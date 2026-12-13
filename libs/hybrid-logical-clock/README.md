# hybrid-logical-clock

Hybrid Logical Clock - Provide hybrid logical clock operations with timezone/version awareness, injectable clocks and deterministic test support where relevant.

Priority: **P2**. Domain: Time, Scheduling & Localization.
Placement: official library package (registry).

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
