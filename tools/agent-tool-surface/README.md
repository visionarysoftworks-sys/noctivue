# agent-tool-surface

Agent Tool Surface - Expose libraries and tooling through machine-readable tool descriptions for AI assistants and agents.

Priority: **P1**. Domain: The Noctivue Edge.
Channel: **sdk-tool** (`tools/`). Not a stdlib package.

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets.

## Tests

    noct test
