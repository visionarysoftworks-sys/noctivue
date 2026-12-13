# cli-arguments

CLI Arguments - Provide cli arguments tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.

Priority: **P1 - Launch differentiator**. Domain: Developer Tools, Build & Package Ecosystem.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- ArgSpec { name, short, long, takes_value, required }
- parse(args, specs)
- flag(name) / positional(index)
- help_text
- ParseError { kind, message }
- unknown argument errors

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
