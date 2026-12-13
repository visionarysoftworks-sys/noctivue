# overflow-safe-integers

Overflow Safe Integers - Integer types that check, saturate or wrap explicitly, with overflow trapping on by default in every build mode.

Priority: **P1**. Domain: Language Pain-Point Fixes.
Placement: official library package (registry).

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
