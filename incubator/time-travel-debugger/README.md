# time-travel-debugger

Time Travel Debugger - Record execution deterministically and step forwards or backwards through program state, with a queryable history of any value.

Priority: **P1**. Domain: Frontier: Creatively New Capabilities.
Channel: **incubator** (`incubator/`). Not a stdlib package.

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets. Quality gate extended: add a documented pilot, an owner and a rollback plan before promotion beyond incubator status.

## Tests

    noct test
