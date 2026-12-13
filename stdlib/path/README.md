# path

Path - Provide cross-platform path operations with clear atomicity, permissions, streaming and failure semantics.

Priority: **P0 - Launch critical**. Domain: Filesystem, Storage & Data Access.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Path
- join / parent / file_name / stem / extension
- is_absolute / is_relative
- normalize
- components
- with_extension
- display
- separator()

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
