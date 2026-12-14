# capabilities

Explicit capability sets for Noctivue: an application states which
capabilities it grants and which it denies, and every check is answered from
that value - no ambient authority, no globals. `CapabilitySet` is pure value
data: no I/O, no platform adapter, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Capabilities").

## Modules

| Module | Responsibility |
| --- | --- |
| `capability_set` | `CapabilitySet`; `empty`, `declare`, `grant`, `deny`, `merge`, `granted_names`, `denied_names` |
| `policy` | Queries and enforcement: `has`, `require`, `missing`, `is_subset` |
| `render` | `describe` - stable one-line text |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`capabilities`):

```noctivue
import @capabilities
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import capability_set
import policy
import render
```

## Model

```noctivue
struct CapabilitySet:
    granted: [String]
    denied: [String]
```

- A name is **declared** when it appears in either list.
- `declare` introduces a name as granted. A name is declared once; a second
  `declare` is an error, whether the name is currently granted or denied.
- `deny` moves a granted name to `denied`, or records a name that was never
  declared - denying authority is always safe. Denial is terminal for
  `grant`: a denied name cannot be granted again in the same set. Build a
  fresh set instead.
- The two lists are kept disjoint and duplicate-free by every constructor.
  The fields are public, so a hand-built set can break that; queries are
  defensive and treat a name in both lists as denied.
- Every operation returns a fresh value; nothing mutates its input. Lists
  keep insertion order, so the same sequence of operations always produces
  the same result.

## Public API

| Item | Signature | Meaning |
| --- | --- | --- |
| `CapabilitySet` | `{ granted: [String], denied: [String] }` | The permission set. |
| `empty` | `() -> CapabilitySet` | Nothing granted, nothing denied. |
| `declare` | `(CapabilitySet, String) -> Result<CapabilitySet, String>` | Declare and grant a name. Errors on an empty or already-declared name. |
| `grant` | `(CapabilitySet, String) -> Result<CapabilitySet, String>` | Grant a declared, not denied name. Idempotent. |
| `deny` | `(CapabilitySet, String) -> Result<CapabilitySet, String>` | Deny a name (declared or not). Idempotent. |
| `has` | `(CapabilitySet, String) -> Bool` | Granted and not denied. |
| `require` | `(CapabilitySet, String) -> Result<Unit, String>` | `Ok` when held, otherwise a specific error. |
| `describe` | `(CapabilitySet) -> String` | Stable one-line rendering. |
| `missing` | `(CapabilitySet, [String]) -> [String]` | Required names that are not held, in order, without duplicates. |
| `merge` | `(CapabilitySet, CapabilitySet) -> CapabilitySet` | Union of grants and denials; **deny wins**. |
| `granted_names` | `(CapabilitySet) -> [String]` | Effectively granted names (granted minus denied). |
| `denied_names` | `(CapabilitySet) -> [String]` | Explicitly denied names. |
| `is_subset` | `(CapabilitySet, CapabilitySet) -> Bool` | Every capability held by `a` is held by `b`. |

## Errors

`declare`, `grant`, `deny` and `require` reject an empty name with
`capability name must not be empty`. The remaining messages are specific:

- `capability already declared: NAME` - `declare` on a granted name;
- `capability already declared as denied: NAME` - `declare` on a denied name;
- `capability not declared: NAME` - `grant` on a name never declared;
- `capability denied: NAME` - `grant` or `require` on a denied name;
- `capability not granted: NAME` - `require` on an undeclared name.

## Describe

The format is fixed so logs and tests can compare exact strings:

- empty set: `capabilities: none`
- otherwise: `capabilities: granted [a, b]; denied [c]`

Names appear in insertion order, comma-separated.

## Usage

```noctivue
import capability_set
import policy
import render

fn main():
    let base = capability_set::empty()
    let app = capability_set::declare(base, "fs.read")
    // ... handle the Result ...
    println(render::describe(app))
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

## Tests

    noct test

Six suites cover the declaration lifecycle and its errors, policy queries
(including hand-built overlapping sets), deny-wins merging, exact
`describe` output, package metadata, and the barrel surface.

## Limitations

- `require` returns `Result<Unit, String>` rather than `Result<(), String>`:
  `()` is only a type spelling in this language version, and `Unit` is its
  name. Match it with `Ok(_)`.
- `deny` is terminal within a set - there is no un-deny. Merge with a fresh
  set that grants the name when a denial must be lifted.
- `is_subset` compares effective permissions only; a denial that removes
  nothing from the left set does not affect the answer.
- Lists are plain `[String]`, so lookups are linear. That is deliberate for
  a small, explicit permission set.
