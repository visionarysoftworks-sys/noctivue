# package-resolver

Package Resolver - Provide package resolver tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.

Priority: **P0 - Launch critical**. Domain: Developer Tools, Build & Package Ecosystem.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Requirement { name, range }
- Candidate { name, version }
- resolve(requirements, candidates)
- conflicts
- select highest satisfying
- ResolutionError
- lock entries

## Dependencies

Build after: version, error-chain.

## Tests

    noct test
