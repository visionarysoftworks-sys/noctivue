# effect-tracking

Declare and check effects (I/O, network, time, randomness, process) in
function signatures.

Priority: **P1 - Launch differentiator**. Domain: The Noctivue Edge.

An effect is *what a computation touches*: a closed vocabulary of `Io`,
`Network`, `Time`, `Random` and `Process`. An `EffectSet` is an ordered,
duplicate-free collection of those names. The package is pure value data: no
global registry, no ambient authority, and every operation returns a fresh
value.

## API

### `effect`

| Item | Signature | Notes |
|---|---|---|
| `Effect` | `enum` | `Io()`, `Network()`, `Time()`, `Random()`, `Process()` - declared with `()` and used **bare** (`Io`). |
| `effect_name` | `(Effect) -> String` | Stable lowercase wire name: `io`, `network`, `time`, `random`, `process`. |
| `is_known_effect` | `(String) -> Bool` | True for exactly the five canonical names. |

### `effect_set`

| Item | Signature | Notes |
|---|---|---|
| `EffectSet` | `struct { effects: [String] }` | Public field; every constructor keeps names known and unique. |
| `empty` | `() -> EffectSet` | A pure computation. |
| `mark` | `(EffectSet, Effect) -> Result<EffectSet, String>` | Idempotent. `Err` only when the input set is malformed. |
| `has` | `(EffectSet, Effect) -> Bool` | Membership. |
| `require` | `(EffectSet, Effect) -> Result<(), String>` | `Err("missing required effect: ...")` when absent. |
| `merge` | `(EffectSet, EffectSet) -> EffectSet` | Union, first occurrence wins. |
| `difference` | `(EffectSet, EffectSet) -> EffectSet` | `a - b`, keeping `a`'s order. |
| `validate` | `(EffectSet) -> [String]` | Unknown and duplicate names, in storage order. |
| `describe` | `(EffectSet) -> String` | `EffectSet(io, network)` or `EffectSet(empty)`. |
| `effect_names` | `(EffectSet) -> [String]` | The stored names. |

`mark` and `require` return `Result`; `unit_value()` is the internal helper
that makes `Ok(())` expressible (`()` is a type but not an expression in
Noctivue).

## Example

```nv
import effect
import effect_set

fn main():
    let declared = effect_set::empty()
    match effect_set::mark(declared, effect::Network):
        Ok(with_network):
            let shown = effect_set::describe(with_network)
            println(shown)                       // EffectSet(network)
            let allowed = effect_set::has(with_network, effect::Network)
            println("network: {allowed}")         // network: true
        Err(e):
            println("mark failed: {e}")
```

Run the shipped example from the package root:

```text
noct run examples/minimal.nv
```

## Design notes

- **Names, not enum values.** `EffectSet` stores `[String]` because enums are
  move-only in this language. Names copy and render freely, and a set can be
  merged or printed without consuming its elements.
- **The field is public, the invariants are checked.** A hand-built set may be
  malformed; `validate` reports it, `mark` refuses to extend it, and queries
  never crash on it.
- **No `const`.** The vocabulary is a function (`is_known_effect`) rather than
  a constant table, per the language's missing module constants.

## Tests

```text
noct test
```

## Dependencies

None.
