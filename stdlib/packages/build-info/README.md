# build-info

Reproducible build provenance as explicit data.

`BuildInfo` records exactly what a build pipeline injected: package name and
version, commit, target, dirty flag, and profile. Nothing in this package reads
the clock, the filesystem or the environment, so two builds with the same
inputs produce the same record and the same rendered identity.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

## Pipeline injection

A real build pipeline injects these values (CI variables, generated source, or
a release tool) and calls `from_inputs`. The record is only as trustworthy as
the values the pipeline supplied.

The current Noctivue toolchain has no build-metadata injection hook, so
`current()` returns a **documented unknown record** instead of a plausible
placeholder. A checkout default is labeled as such and must never be mistaken
for a release identity:

| field             | checkout default | meaning                       |
|-------------------|------------------|-------------------------------|
| `package_name`    | `"unknown"`      | not recorded                  |
| `package_version` | `"unknown"`      | not recorded                  |
| `commit`          | `""`             | no commit input               |
| `target`          | `"unknown"`      | not recorded                  |
| `dirty`           | `false`          | no change state was observed  |
| `profile`         | `"unknown"`      | not recorded                  |

## API

| function | contract |
|---|---|
| `unknown() -> BuildInfo` | the documented checkout default above |
| `current() -> BuildInfo` | provenance for the running program; currently `unknown()` |
| `from_inputs(package_name, package_version, commit, target, dirty, profile) -> Result<BuildInfo, String>` | validate and construct a record |
| `describe(info) -> String` | stable `name@version (target, commit, dirty)` |
| `provenance(info) -> String` | stable `key=value; ...` list of every field |
| `fields() -> [String]` | field names in declaration order |
| `is_release(info) -> Bool` | true only for a clean `release` profile |
| `short_commit(info, length) -> Result<String, String>` | bounded commit prefix |
| `compare(a, b) -> Bool` | exact identity across all six fields |

`from_inputs` rejects a blank package name or version, and a commit that is
present but not 7..40 hexadecimal characters (upper or lower case). An empty
commit means "no commit input" and is allowed.

`describe` renders an absent commit or target as `unknown`, and the dirty slot
as `dirty` or `clean`. `short_commit` fails for an absent commit, a
non-positive length, a non-hex commit, or a length beyond the commit.

## Example

```nv
import build_info
import format

fn main():
    match build_info::from_inputs(
        "noctivue", "0.1.0", "9f2c1ab4d6e8",
        "x86_64-pc-windows-msvc", false, "release"
    ):
        Ok(info):
            println(format::describe(info))
        Err(e):
            println("invalid build inputs: {e}")
    println(format::describe(build_info::current()))
```

Run `noct run examples/minimal.nv` for the full example. Its output:

```text
pipeline build: noctivue@0.1.0 (x86_64-pc-windows-msvc, 9f2c1ab4d6e8, clean)
  short commit: 9f2c1ab
  release: true
  provenance: package_name=noctivue; package_version=0.1.0; commit=9f2c1ab4d6e8; target=x86_64-pc-windows-msvc; dirty=clean; profile=release
checkout default: unknown@unknown (unknown, unknown, clean)
  short commit: unavailable (build info has no commit to shorten)
  release: false
fields: 6
```

## Modules

- `lib/build_info.nv` - the record, constructors, validation, identity
  (`compare`, `is_release`, `short_commit`).
- `lib/format.nv` - `describe`, `provenance`, `fields`.
- `lib/api.nv` - package metadata and the machine-readable capability list.
- `lib/main.nv` - barrel; import this.

No dependencies beyond the language core.

## Tests

    noct test

The suite covers input validation, the documented unknown record, exact
identity, release classification, commit shortening, rendering, and the barrel.
