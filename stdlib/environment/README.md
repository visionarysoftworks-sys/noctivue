# environment

The process environment as an **explicit value**, plus the small, documented
host surface this runtime actually supports.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

## Model

    Environment {
        vars: [[String]],   // ordered [name, value] pairs
        cwd: String         // current directory, "" when unknown
    }

A pair is a 2-element list because tuple values are unimplemented. Every
function in `lib/environment.nv` is pure: `set`, `remove` and
`set_current_dir` return a fresh value and never touch the host process.
Variable names are validated (non-empty, no `=`); values are unrestricted.

## API

`lib/environment.nv`:

- `Environment`, `empty`, `new`
- `validate_key`, `is_valid_key`
- `get`, `set`, `remove`
- `variables`, `variable_count`
- `current_dir`, `set_current_dir`
- `args` - explicit `Err`: this runtime exposes no argument builtin
- `home_dir` - `HOME`, then `USERPROFILE`
- `snapshot`, `restore`
- `equal`, `describe`

`lib/host.nv` (the only impure module):

- `host_variable_names` - the documented subset that is read
- `host_from_builtin` - reads those variables; `cwd` from `PWD`
- `host_home_dir`
- `apply` - writes well-formed pairs back through `env_set_builtin`

## Host capabilities (verified, not assumed)

- `env_get_builtin` / `env_set_builtin` exist in the interpreter.
- There is **no** enumeration, argument, current-directory or
  remove-variable builtin, so `host_from_builtin` reads a documented subset,
  `args` is an explicit error, and `apply` cannot remove variables or change
  the directory. Those refusals are visible in the API, never silent no-ops.
- The native runtime currently implements only environment mutation
  (`noctivue_rt_env_set`); reads are interpreter-backed.

## Dependencies

None beyond the language core.

## Tests

    noct test

Test files: `tests/environment_test.nv` (pure operations),
`tests/host_test.nv` (host read/write), `tests/barrel_test.nv` (barrel).

## Example

    noct run examples/minimal.nv
