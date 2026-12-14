# feature-flags

Declared feature flags with explicit state transitions and deterministic
merging for Noctivue.

A `FlagSet` is an ordered list of named flags. Every operation is a pure
function of its arguments: `define`, `enable`, `disable` and `merge` return a
fresh set instead of mutating shared state. There is **no hidden global
registry** and no environment lookup here, so two sets never influence each
other, tests need no reset, and the same inputs always produce the same
output.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

| Module | Contents |
| --- | --- |
| `lib/flag.nv` | `Flag`, constructors, accessors, equality |
| `lib/flag_set.nv` | `FlagSet`, declaration, transitions, queries, merge, validation, rendering |
| `lib/api.nv` | package metadata and the implemented capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Values

- `Flag { name: String, enabled: Bool }` - one declared flag.
- `FlagSet { flags: [Flag] }` - declared flags in declaration order.

### Single flags (`flag.nv`)

- `new_flag(name) -> Flag` - a disabled flag; the name is not validated here.
- `flag_name(item) -> String`, `flag_enabled(item) -> Bool` - accessors.
- `with_enabled(item, enabled) -> Flag` - a fresh flag with the same name and a
  new state.
- `same_flag(a, b) -> Bool` - structural equality (name and state).

### Sets (`flag_set.nv`)

- `empty() -> FlagSet` - no declared flags.
- `flag_count(set) -> Int` - number of declared flags.
- `is_defined(set, name) -> Bool` - whether `name` was declared.
- `define(set, name) -> Result<FlagSet, String>` - declare a new flag,
  disabled, appended in declaration order. The name must be non-empty and not
  already defined; both violations are errors.
- `enable(set, name) -> Result<FlagSet, String>` - enable a declared flag.
  Idempotent; an unknown name is an error.
- `disable(set, name) -> Result<FlagSet, String>` - disable a declared flag.
  Idempotent; an unknown name is an error.
- `is_enabled(set, name) -> Bool` - `true` only when `name` is declared and
  enabled. Unknown names are `false`; use `is_defined` to tell the two cases
  apart.
- `names(set) -> [String]` - declared names in declaration order.
- `enabled_names(set) -> [String]` - enabled names in declaration order.
- `merge(base, overrides) -> Result<FlagSet, String>` - apply `overrides` on
  top of `base`. Every override must name a flag declared in `base`, otherwise
  the whole merge is an error with no partial result. Within `overrides`,
  later entries win (last wins), so a duplicated name resolves to its last
  state. The result keeps `base`'s declaration order and never adds or removes
  flags.
- `validate(set) -> [String]` - structural problems in declaration order:
  empty names and duplicate names. An empty list means the set is valid.
  `define` never produces an invalid set; this checks sets assembled by hand
  from the public struct fields.
- `describe(set) -> String` - deterministic one-line rendering, e.g.
  `FlagSet(2 flags): dark-mode=enabled, beta-api=disabled`, or
  `FlagSet(0 flags)` when empty.

### Metadata (`api.nv`)

`package_name`, `package_priority`, `capabilities`, `capability_count`.

## Example

```nv
import flag_set

fn expect_ok(result: Result<flag_set::FlagSet, String>) -> flag_set::FlagSet:
    match result:
        Ok(set): set
        Err(e): panic("unexpected error: {e}")

fn base() -> flag_set::FlagSet:
    let a = expect_ok(flag_set::define(flag_set::empty(), "dark-mode"))
    let b = expect_ok(flag_set::define(a, "beta-api"))
    expect_ok(flag_set::enable(b, "beta-api"))

fn main():
    let summary = flag_set::describe(base())
    println("base:      {summary}")
```

Run the shipped example from the package root:

    noct run examples/minimal.nv

Output:

    base:      FlagSet(2 flags): dark-mode=disabled, beta-api=enabled
    dark:      false
    enabled:   beta-api
    merged:    FlagSet(2 flags): dark-mode=enabled, beta-api=enabled
    duplicate: flag `dark-mode` is already defined

## Tests

    noct test

The suite covers declaration order and default state, duplicate and empty name
rejection, enable/disable transitions (including idempotence and unknown
names), name queries, merge precedence and last-wins behaviour, unknown
override rejection, structural validation of hand-built sets, deterministic
rendering, single-flag equality, and the barrel surface.

## Language notes

- `names` and `enabled_names` grow lists with `list_append_builtin`, the
  language's list-growth primitive (available to the interpreter and type
  checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- `state` is a soft keyword, so assignment targets avoid that exact name.
