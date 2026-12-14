# version

The language's own version type: SemVer parsing, rendering, precedence,
compatibility, requirements, and bumps, for manifests and build info.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## Public API

Import the barrel (`lib/main.nv`); every item below is available flat, and
the module namespaces (`version_core`, `order`, `compatibility`,
`requirement`, `bump`, `api`) are re-exported as well.

| Item | Signature | Meaning |
| --- | --- | --- |
| `Version` | `{ major: Int, minor: Int, patch: Int, pre: String, build: String }` | A parsed version. `pre`/`build` are the section text without their sigil, empty when absent. |
| `parse` | `(String) -> Result<Version, String>` | Parse `MAJOR.MINOR.PATCH[-pre][+build]`. |
| `parse_from` | `(String, Int) -> Result<Version, String>` | Parse starting at an index (used by requirements). |
| `render` | `(Version) -> String` | Canonical rendering; the exact inverse of `parse`. |
| `zero` | `() -> Version` | `0.0.0`, no suffixes. |
| `compare` | `(Version, Version) -> Int` | SemVer precedence: `-1`, `0`, `1`; build metadata ignored. |
| `equals` | `(Version, Version) -> Bool` | Precedence equality (`compare == 0`). |
| `before` / `after` | `(Version, Version) -> Bool` | Strict precedence relations. |
| `is_compatible` | `(Version, Version) -> Bool` | Same major, or same minor while major is 0. |
| `VersionReq` | `{ kind: String, version: Version }` | A requirement: `kind` is `"="` or `"^"`. |
| `parse_requirement` | `(String) -> Result<VersionReq, String>` | Parse `=1.2.3`, `^1.2.3`, or bare `1.2.3` (caret). |
| `requirement_render` | `(VersionReq) -> String` | Canonical requirement spelling. |
| `satisfies` | `(Version, VersionReq) -> Bool` | Does the version satisfy the requirement? |
| `bump_major` / `bump_minor` / `bump_patch` | `(Version) -> Version` | Increment, reset lower fields, clear suffixes. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Parsing rules

`MAJOR.MINOR.PATCH`, digits only, no leading zeros (`01.0.0` is an error).
An optional `-pre-release` and `+build-metadata` follow:

- pre-release identifiers are dot-separated, non-empty, and drawn from
  ASCII alphanumerics and `-`; a wholly numeric identifier may not carry a
  leading zero (`1.0.0-01` is an error, `1.0.0-0` is not);
- build identifiers use the same character class but MAY carry a leading
  zero (`1.0.0+001`), because build metadata never affects precedence;
- the grammar is ASCII: a non-ASCII character is a named error, never a
  silent guess or a UTF-8 index walk.

Core fields must fit in `Int`; there is no overflow check beyond that.

## Precedence

`compare` implements the SemVer rules in order: numeric core first, a
pre-release below its release (`1.0.0-alpha < 1.0.0`), pre-release
identifiers compared field by field (numeric numerically and below
alphanumeric, more fields higher when all preceding are equal), and build
metadata ignored.

Because build metadata is ignored, `equals` is equality of *precedence*,
not of spelling: `1.0.0+a` equals `1.0.0+b`. Compare `.build` directly when
the spelling matters.

## Compatibility

`is_compatible(a, b)` answers "may these two versions be mixed?": the same
major version, or the same minor while major is 0. It is symmetric and
ignores pre-release/build metadata. Note that `0.0.2` is compatible with
`0.0.1` (same minor 0) even though the caret requirement `^0.0.1` is exact
— the two questions are different.

## Requirements

- `=1.2.3` — exact pin: precedence equality. `1.2.3+build` matches,
  `1.2.3-rc.1` does not.
- `^1.2.3` (or bare `1.2.3`) — caret: `>=1.2.3, <2.0.0`. For a `0.x` base
  the minor is the ceiling (`^0.2.3` is `>=0.2.3, <0.3.0`); for `0.0.x`
  the patch is (`^0.0.1` is exactly `0.0.1`).
- A pre-release candidate is admitted only when the requirement's base is
  itself a pre-release on the same `MAJOR.MINOR.PATCH` core. So `^1.2.3`
  rejects `1.5.0-rc.1`, `^1.2.3-rc.1` admits `1.2.3-rc.2` and `1.2.3`, and
  `^0.0.1` is exact for pre-releases too.
- Compound ranges (`>=1.0, <2.0`) are not supported; a `VersionReq` with
  an unknown `kind` simply fails to satisfy.

## Bumps

`bump_major`/`bump_minor`/`bump_patch` increment one field, reset the
fields below it, and clear the pre-release and build sections: bumping
`1.2.3-rc.1+build.5` at minor gives `1.3.0`. Build a `Version` literal
directly when a suffix should be kept.

## Usage

```noctivue
import version

fn main():
    match version::parse("1.2.3-rc.1+build.5"):
        Ok(v):
            println(version::render(v))
        Err(e):
            println("bad version: {e}")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

## Tests

    noct test

Six suites cover valid and invalid spellings, precedence rules,
caret/exact requirements (including the 0.0.x and pre-release rules),
bumps/compatibility, and the barrel surface.

## Limitations

- Only `=` and `^` requirement kinds exist; there is no `~`, range, or
  wildcard syntax.
- `Int` fields are not range-checked on parse or bump; a field that
  overflows `Int` wraps or errors according to the runtime's integer
  semantics.
- `compare` is a total order on precedence classes, not on spellings:
  build metadata is deliberately ignored.
