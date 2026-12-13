# atomic-file

Atomic File - Write files using safe temporary-file and atomic-replacement patterns.

Priority: **P0 - Launch critical**. Domain: Filesystem, Storage & Data Access.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- write_atomic(path, bytes)
- temp_path(path)
- replace(temp, target)
- sync_parent_dir
- cleanup_on_error
- AtomicError

## Dependencies

Build after: path.

## Tests

    noct test
