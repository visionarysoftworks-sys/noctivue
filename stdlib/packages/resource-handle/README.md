# resource-handle

Generational resource handles: a small slot table where every allocation
returns `Handle { id, generation }`. Releasing a resource marks its slot free
and **bumps the generation**, so an old handle can never alias the next
resource in the same slot - it is reported stale instead of used.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Resource Handle").

The package is self-contained: plain Noctivue values, no I/O, no globals, no
dependencies.

## Layout

| Module | Responsibility |
| --- | --- |
| `lib/handle.nv` | `Handle`; `new`, `value`, `generation_of_handle`, `is_valid`, `equals`, `handle_key`, `describe_handle` |
| `lib/table.nv` | `Slot`, `HandleTable`, `Created`; `empty_table`, `create`, `get`, `contains`, `release`, `live_count`, `generation_of`, `is_stale`, `describe` |
| `lib/api.nv` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | Barrel; re-exports both namespaces |

## Imports

SDK consumers import the built-in package barrel (manifest name
`resource_handle`):

```noctivue
import @resource_handle
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import handle
import table
```

## API

### Handle (`handle.nv`)

- `Handle { id: Int, generation: Int }` - a slot id plus the generation it was
  issued at.
- `new(id, generation) -> Result<Handle, String>` - rejects a negative id or
  generation.
- `value(handle) -> Int` - the slot id.
- `generation_of_handle(handle) -> Int` - the generation the handle carries.
- `is_valid(handle) -> Bool` - both parts are non-negative (structural only;
  it does not consult a table).
- `equals(a, b) -> Bool` - same slot and same generation.
- `handle_key(handle) -> String` - canonical `id:generation` text.
- `describe_handle(handle) -> String` - `"valid handle 2:0"` /
  `"invalid handle -1:0"`.

### HandleTable (`table.nv`)

- `Slot { occupied: Bool, generation: Int, payload: String }`
- `HandleTable { slots: [Slot] }`
- `Created { handle: Handle, table: HandleTable }`
- `empty_table() -> HandleTable`
- `size(table) -> Int` - slots, live plus free; slot ids are `0 .. size - 1`.
- `create(table, payload) -> Result<Created, String>` - allocates in the first
  free slot or appends one; rejects an empty payload.
- `get(table, handle) -> Result<String, String>` - the payload of a live
  handle, with a specific error for unknown, released or reused handles.
- `contains(table, handle) -> Bool` - live and current.
- `release(table, handle) -> Result<HandleTable, String>` - frees the slot and
  bumps its generation; rejects unknown, released or reused handles.
- `live_count(table) -> Int` - occupied slots.
- `generation_of(table, handle) -> Result<Int, String>` - the generation
  currently recorded in the handle's slot (equal to the handle's own for a
  live handle, newer for a stale one); an id outside the table is an error.
- `is_stale(table, handle) -> Bool` - true for unknown ids, released slots and
  old generations.
- `describe(table, handle) -> String` - liveness report, including the payload
  when live.

## Semantics

- Slot ids are stable: the slot list only grows, so id `n` always names slot
  `n`; only generations change.
- `create` reuses the first free slot at its current generation. `release`
  stores `generation + 1`, so a reallocated slot hands out a fresh handle and
  every earlier handle for it is stale.
- Error messages distinguish the three failure modes: an **unknown** id
  (outside the table), a **released** slot (no current occupant), and a
  **reused** slot (occupied at a newer generation).
- Every operation is pure: it returns a fresh table and never mutates the
  input, so a caller may keep both the old and the new value.

## Example

```noctivue
import handle
import table

fn main():
    var store = table::empty_table()
    match table::create(store, "window"):
        Ok(created):
            store = created.table
            match table::get(store, created.handle):
                Ok(payload): println(payload)
                Err(e): println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
created handle 0:0 (slot 0, generation 0)
payload: window
live handles: 1
released 0:0: live=0 stale=true
read after release: stale handle 0:0: slot 0 was released (next generation 1)
reused slot: 0:1
handle 0:1: live (payload panel)
```

## Tests

    noct test

`tests/handle_test.nv` covers construction and rejection, accessors,
equality, validity and keys. `tests/table_test.nv` covers the create/get/
release lifecycle, counts and descriptions. `tests/reuse_test.nv` covers
generational reuse, stale detection, unknown and negative ids, and empty
payload rejection. `tests/barrel_test.nv` checks the `main` barrel.
`tests/smoke_test.nv` checks the metadata surface.

## Limitations

- Payloads are `String` only; a typed payload needs a concrete wrapper (the
  language's generics are not reliably monomorphised).
- The table never shrinks: released slots are kept for reuse so ids stay
  stable.
- Generation overflow is not checked; `Int` overflow is not a guaranteed
  wraparound, so a slot would need more than 2^63 releases to be a concern.
- There is no global registry and no persistence: a `HandleTable` is a value
  the caller owns and threads forward.
