# system-info

System Info - Expose system info through a portable abstraction or carefully isolated native interface with explicit ownership and error handling.

Priority: **P2 - Post-launch / specialist**. Domain: Operating Systems, Processes & FFI.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- SystemInfo
- cpu_count
- total_memory / available_memory
- os_version / hostname
- uptime
- describe

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
