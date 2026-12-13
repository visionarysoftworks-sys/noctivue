# process-spawn

Process Spawn - Expose process spawn through a portable abstraction or carefully isolated native interface with explicit ownership and error handling.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Command { program, args, env, cwd, stdin, stdout, stderr }
- spawn / wait / output
- kill / terminate
- ExitStatus integration
- ProcessId
- pipe capture

## Dependencies

Build after: exit-status, environment, path.

## Tests

    noct test
