# window-management

Window Management - Provide window management UI capabilities with keyboard support, accessibility semantics, DPI awareness, theming and automated tests.

Priority: **P0**. Domain: GUI, Desktop & Application UI.
Channel: **flagship** (`flagship/`). Not a stdlib package.

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
