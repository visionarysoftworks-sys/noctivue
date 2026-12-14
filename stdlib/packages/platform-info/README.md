# platform-info

Declared platform facts for Noctivue, with an explicit environment adapter.

Status: **implemented** (`0.0.1`). Priority: **P0 - Launch critical**.
Domain: Core Types, Errors & Diagnostics. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

This package never probes the machine, runs a command, or caches a global.
It records what a caller or an environment variable *declared*, and it says
`unknown` when nothing was declared.

## Where each fact comes from

`PlatformInfo` has five fields. Only the first two have sources beyond the
value itself:

| Field | Source |
|---|---|
| `os` | Constructor (`windows()`, `linux()`, `macos()`) or `unknown()`; `host_from_env()` derives it from `OS` / `OSTYPE`. |
| `arch` | `unknown()` in every family constructor; `with_arch` supplies an adapter-observed name; `host_from_env()` derives it from `PROCESSOR_ARCHITECTURE` (Windows) or `HOSTTYPE` / `MACHTYPE` / `PROCESSOR_ARCHITECTURE` (Unix). |
| `family` | Derived from `os`: `windows`, `unix` (macOS and Linux), or `unknown`. |
| `path_separator` | Derived from `family`: `\`, `/`, or empty when unknown. |
| `executable_suffix` | Derived from `family`: `.exe`, or empty on Unix/unknown. |

There are **no compile-time platform facts** in the language today: no
`cfg`, no target constant, no OS/arch intrinsic. `current()` therefore
returns the documented `unknown()` value instead of guessing. The
environment-derived path is opt-in and lives in `host_from_env()`.

`host_from_env()` reads exactly `OS`, `OSTYPE`, `PROCESSOR_ARCHITECTURE`,
`HOSTTYPE` and `MACHTYPE` through the language's explicit
`env_get_builtin`. The decision logic is pure and injectable:
`from_hints(EnvHints)` takes the raw strings, so tests never depend on the
host's environment.

`supported_targets()` returns the families this package models
(`windows`, `linux`, `macos`). It is a declaration of what the data can
describe, **not** a probe and not a claim that any host has been tested.

## Adapter honesty

An adapter must not claim a platform it has not tested. Prefer
`unknown()` over guessing; use `with_arch` only for an architecture you
actually observed; call `validate` before trusting a hand-built value.
`validate` rejects inconsistent declarations (unknown OS with a known
family, a Windows separator on Unix, an empty architecture, and so on).

## Public API

Barrel: `import main` (or the modules directly).

`info`:

- `PlatformInfo { os, arch, family, path_separator, executable_suffix }`
- `windows()`, `linux()`, `macos()`, `unknown()`
- `with_arch(info, arch)`
- `current()`
- `is_windows(info)`, `is_linux(info)`, `is_macos(info)`,
  `is_unknown(info)`, `is_unix(info)`
- `equal(a, b)`
- `describe(info)`
- `supported_targets()`
- `validate(info) -> Result<PlatformInfo, String>`

`host`:

- `EnvHints { os, ostype, arch, hosttype, machtype }`
- `empty_hints()`, `hints(os, ostype, arch)`
- `from_hints(input) -> Result<PlatformInfo, String>` (pure)
- `host_from_env() -> Result<PlatformInfo, String>` (reads the environment)

`api`: `package_name()`, `package_priority()`, `capabilities()`,
`capability_count()`.

## Example

From this directory:

```text
noct run examples/minimal.nv
```

Output on a Windows x86-64 host:

```text
platform-info - P0 - Launch critical
declared windows: PlatformInfo { os: windows, arch: unknown, family: windows, path_separator: `\`, executable_suffix: `.exe` }
explicit unknown: PlatformInfo { os: unknown, arch: unknown, family: unknown, path_separator: ``, executable_suffix: `` }
modeled target: windows
modeled target: linux
modeled target: macos
environment host: PlatformInfo { os: windows, arch: x86_64, family: windows, path_separator: `\`, executable_suffix: `.exe` }
```

The first line is metadata; the `windows` and `unknown` lines are
constructor facts; the `environment host` line varies by machine and is
the only environment-derived output.

## Tests

From this directory:

```text
noct test
```

Test files: `tests/smoke_test.nv` (declared surface), `tests/info_test.nv`
(constructors, predicates, equality, description), `tests/host_test.nv`
(injected environment decisions and the real read), and
`tests/validate_test.nv` (inconsistent declarations are rejected).

## Dependencies

None beyond the language core.
