# identity

Typed identity values and explicit allocation for Noctivue.

An `Id` is a `(kind, value)` pair. `kind` names the domain (`"widget"`,
`"user"`, `"session"`, ...) and `value` is a non-negative integer inside that
domain. There is **no global counter**: allocation is a value the caller owns
and threads forward, so tests, snapshots and replays are deterministic.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

| Module | Contents |
| --- | --- |
| `lib/id.nv` | `Id`, validation, equality, canonical keys, parsing |
| `lib/source.nv` | `IdSource`, `Allocation`, explicit allocation |
| `lib/api.nv` | package metadata and the implemented capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Values (`id.nv`)

- `Id { value: Int, kind: String }`
- `from_int(kind, value) -> Result<Id, String>` - rejects an empty kind or a
  negative value.
- `value(id) -> Int`, `kind(id) -> String`
- `equals(a, b) -> Bool`
- `is_valid(id) -> Bool` - non-empty kind and non-negative value.
- `key(id) -> String` - canonical `kind:value` text.
- `parse_key(text) -> Result<Id, String>` - parses the canonical form. The last
  `:` is the separator, so kinds may contain colons. The value must be plain
  decimal (no sign, whitespace or leading zeros) and non-negative, so every
  parsed id is valid.
- `describe(id) -> String` - human-readable validity report.
- `root(kind) -> Id` - the first id of a domain (`value` 0).
- `max_value() -> Int` - the largest id value (`Int` is signed 128-bit).

### Allocation (`source.nv`)

- `IdSource { kind: String, next: Int }`
- `Allocation { id: Id, source: IdSource }`
- `source(kind) -> Result<IdSource, String>` - a fresh allocator at value 0;
  rejects an empty kind.
- `allocate(source) -> Allocation` - returns the current id and the advanced
  source. It saturates at exhaustion: an exhausted source yields the current
  value again and is returned unchanged, and a negative source yields an
  invalid id rather than wrapping around.
- `allocate_checked(source) -> Result<Allocation, String>` - like `allocate`,
  but rejects an exhausted or negative source.
- `is_exhausted(source) -> Bool`, `max_value() -> Int` (delegates to
  `id::max_value`).

## Example

```nv
import id
import source

fn main():
    match source::source("widget"):
        Ok(src):
            let first = source::allocate(src)
            let second = source::allocate(first.source)
            let first_key = id::key(first.id)
            let second_key = id::key(second.id)
            let same = id::equals(first.id, second.id)
            println("first:  {first_key}")
            println("second: {second_key}")
            println("equal:  {same}")
            match id::parse_key(second_key):
                Ok(parsed):
                    let round_trip = id::equals(parsed, second.id)
                    println("parsed: {second_key} -> same id: {round_trip}")
                Err(e):
                    println("parse failed: {e}")
        Err(e):
            println("source failed: {e}")
    let root_id = id::root("widget")
    let root_key = id::key(root_id)
    println("root:   {root_key}")
```

Run the shipped example from the package root:

    noct run examples/minimal.nv

Output:

    first:  widget:0
    second: widget:1
    equal:  false
    parsed: widget:1 -> same id: true
    root:   widget:0

## Tests

    noct test

The suite covers construction and validation, equality, canonical key
round-trips (including non-ASCII and nested kinds), malformed key rejection,
allocator uniqueness and determinism, per-kind independence, and
exhaustion/negative-source handling.
