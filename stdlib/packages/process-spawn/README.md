# process-spawn

Process invocation as an explicit **value**, with real output capture where
the runtime supports it and documented refusals everywhere else.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

## Model

    Command {
        program: String,
        args: [String],
        env: [[String]],   // [name, value] pairs
        cwd: String        // "" = inherit
    }

Building a command never starts a process. `with_env` validates names
(non-empty, no `=`). `validate` rejects an empty program.

## API

`lib/command.nv`:

- `Command`, `new`, `with_arg`, `with_env`, `with_cwd`
- `validate_env_key`, `validate`, `describe`

`lib/process.nv`:

- `ProcessId`, `process_id`, `is_valid`
- `ExitStatus { code, signal }`, `exit_status`, `succeeded`,
  `describe_status`
- `Output { status, stdout, stderr }`
- `output` / `run_command` - blocking run with captured stdout and stderr
- `spawn_process`, `wait`, `kill`, `terminate` - documented `Err` refusals
  (`spawn` is a reserved keyword, hence the longer name)

## Host capabilities (verified, not assumed)

- `process_run_builtin(program, args) -> Result<ProcessOutput, String>`
  exists in the interpreter: it runs to completion and captures stdout and
  stderr.
- There is **no** spawn, wait, kill, terminate or pid builtin, and the native
  runtime has no process builtin. Those APIs therefore return explicit errors
  rather than pretending.
- `Command.env` and `Command.cwd` travel with the value but are **not**
  applied by `output`: the builtin accepts only program and arguments.
- Signal reporting is unavailable: captured statuses record signal `0`, and a
  negative raw status is an error, never a guess.

## Dependencies

None beyond the language core (`ExitStatus` is modeled locally as an
"ExitStatus-like" struct, per the contract).

## Tests

    noct test

Test files: `tests/command_test.nv`, `tests/process_test.nv` (runs a real
shell command through `cmd /C` or `sh -c`), `tests/barrel_test.nv`.

## Example

    noct run examples/minimal.nv
