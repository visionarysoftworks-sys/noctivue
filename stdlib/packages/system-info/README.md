# system-info

Host system facts as an explicit, validated **value** - and honest errors for
anything the runtime cannot establish.

Priority: **P2 - Post-launch / specialist**. Domain: Operating Systems,
Processes & FFI.

## Model

    SystemInfo {
        cpu_count: Int,          // 0 = unknown
        total_memory: Int,       // bytes, 0 = unknown
        available_memory: Int,   // bytes, 0 = unknown
        os_version: String,      // "" = unknown
        hostname: String,        // "" = unknown
        uptime: Int              // seconds, 0 = unknown
    }

Zero and the empty string are the documented unknown sentinels. The accessors
turn them into explicit `Err`s, so an unsupported field is never reported as a
guess.

## API

`lib/system_info.nv`:

- `SystemInfo`, `unknown`, `from_fields`, `validate`
- `with_cpu_count`, `with_memory`, `with_identity`, `with_uptime`
- accessors: `cpu_count`, `total_memory`, `available_memory`, `os_version`,
  `hostname`, `uptime` - each `Result<_, String>`
- `describe`, `equal`

`lib/hints.nv`:

- `HintValues`, `empty_hints`, `hints`
- `from_hint_values` - pure decision from injected strings
- `from_hints` - the single environment read
- `host_variable_names`, `first_present`

## Host capabilities (verified, not assumed)

The language exposes **no** system-info builtin (no CPU, memory, hostname or
uptime probe), so `SystemInfo` records only what was declared or derived from
documented environment variables:

- `NUMBER_OF_PROCESSORS` - CPU count
- `NOCTIVUE_TOTAL_MEMORY` / `NOCTIVUE_AVAILABLE_MEMORY` - adapter-provided bytes
- `OS_VERSION` - adapter-provided version text (`OS` is a name, not a version)
- `HOSTNAME`, then `COMPUTERNAME` - hostname
- `NOCTIVUE_UPTIME_SECONDS` - adapter-provided uptime

Missing hints stay unknown; malformed hints are errors. Nothing is inferred
from unrelated variables and no machine is probed behind the caller's back.

## Dependencies

None beyond the language core.

## Tests

    noct test

Test files: `tests/system_info_test.nv`, `tests/hints_test.nv`,
`tests/barrel_test.nv`.

## Example

    noct run examples/minimal.nv
