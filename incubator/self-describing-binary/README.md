# self-describing-binary

Self Describing Binary - Binary format that carries schema, units and provenance in-band so files stay readable decades later.

Priority: **P2**. Domain: Frontier: Creatively New Capabilities.
Channel: **incubator** (`incubator/`). Not a stdlib package.

Status: **0.0.1 scaffold**. The public contract is not defined yet.

## Dependencies / integration

Noctivue Core; platform adapters or specialist dependencies as required. Keep public APIs independent of backend choice.

## Quality gate

API docs + examples; unit and integration tests; fuzz/property tests where input-facing; benchmarks for performance-sensitive code; CI on supported targets. Quality gate extended: add a documented pilot, an owner and a rollback plan before promotion beyond incubator status.

## Tests

    noct test
