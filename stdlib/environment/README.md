# environment

Environment - Expose environment through a portable abstraction or carefully isolated native interface with explicit ownership and error handling.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Environment
- get / set / remove
- variables
- current_dir / set_current_dir
- args
- home_dir
- snapshot / restore

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
