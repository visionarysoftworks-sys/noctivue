# package-resolver

Dependency resolution over three-field versions: exact and caret
requirements, highest-satisfying selection, conflict reporting and a
deterministic lock format.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules. It does not talk to a registry: it
resolves a requirement list against a candidate list you provide.

## Public API

Import the barrel (`lib/main.nv`); items are also available under the
`version`, `requirement`, `resolve`, `lock` and `api` namespaces.

| Item | Signature | Meaning |
| --- | --- | --- |
| `Version` | `{ major: Int, minor: Int, patch: Int }` | A release version. |
| `parse_version` | `(String) -> Result<Version, String>` | Strict `MAJOR.MINOR.PATCH`, no leading zeros. |
| `render_version` | `(Version) -> String` | Canonical spelling. |
| `compare` | `(Version, Version) -> Int` | `-1` / `0` / `1`. |
| `Requirement` | `{ name: String, kind: String, version: Version }` | `kind` is `"^"` or `"="`. |
| `Candidate` | `{ name: String, version: Version }` | One available release. |
| `satisfies` | `(Version, Requirement) -> Bool` | Exact or caret match; unknown kinds are `false`. |
| `caret_upper_bound` | `(Version) -> Version` | The exclusive caret ceiling. |
| `Resolved` | `{ name: String, version: Version }` | One chosen release. |
| `resolve` | `([Requirement], [Candidate]) -> Result<[Resolved], String>` | Highest satisfying per name. |
| `conflicts` | `([Requirement], [Candidate]) -> [String]` | Every problem at once. |
| `render_lock` | `([Resolved]) -> String` | Lock text. |
| metadata | `package_name`, `package_priority`, `capabilities`, `capability_count` | The contract surface as data. |

## Semantics

Requirements are grouped by package name. For each name, in
first-requirement order:

1. every candidate is checked against **all** requirements for that name;
2. the highest satisfying candidate wins;
3. no satisfying candidate is an error:
   - `conflict for package \`x\`: no candidate satisfies every requirement`
     when releases exist but none fits;
   - `unknown package \`x\`` when no candidate of that name exists.

Caret means `>= base` and `< next breaking version`: `^1.2.3` is
`>=1.2.3, <2.0.0`; `^0.2.3` is `<0.3.0`; `^0.0.1` is effectively exact.
Candidates no requirement mentions are ignored.

`conflicts` returns exactly the messages `resolve` would return, one per
broken package, so a caller can report all problems at once.

## Lock format

```text
# package-resolver lock v1
app 1.5.0
core 0.4.0
```

One `name SPACE version` line per resolved package, in resolution order,
under a versioned header. No trailing newline.

## Example

Run from the package root:

    noct run examples/minimal.nv

Output:

    resolved 2 package(s)
    # package-resolver lock v1
    app 1.5.0
    core 0.4.0
    problem: conflict for package `app`: no candidate satisfies every requirement
    problem: unknown package `ghost`
    rejected version: expected MAJOR.MINOR.PATCH, got `1.2`

## Tests

    noct test

The suite covers strict version parsing and precedence, exact and caret
matching (including the `0.x` and `0.0.x` rules), unknown requirement
kinds, highest-satisfying selection, requirement intersection, empty
resolution, both error kinds with exact messages, multi-problem
`conflicts`, exact lock text, and the barrel surface.

## Language notes

- `list_append_builtin` is the language's list-growth primitive
  (interpreter and type checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- Versions are parsed with a byte-budget scan: `String.length` counts
  UTF-8 bytes while `s[i]` counts characters, so the ASCII guard plus a
  spent-byte budget keeps every index in range.
- There is no `char -> Int` conversion; digits are matched literally.
