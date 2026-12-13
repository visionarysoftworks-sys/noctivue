# foreign-function-interface

Foreign Function Interface - Define safe wrappers and ownership rules for calls across language boundaries.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- extern fn declaration
- CType mapping (int, long, pointer, struct, string)
- safe pointer wrapper
- call convention
- ownership on return
- null checks
- error on invalid handle

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
