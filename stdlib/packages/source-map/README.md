# source_map

Maps positions in generated or compiled text back to original source
positions: one `Mapping` is a half-open generated range plus the original
offset and file it came from, and a `SourceMap` is an ordered set of them
with non-overlapping generated ranges. It is pure value data: no I/O, no
globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Source Map").

## Modules

| Module | Responsibility |
| --- | --- |
| `mapping` | `Mapping { generated_start, generated_end, original_start, file }`; `make_mapping`, `mapping_length`, `mapping_is_empty`, `mapping_contains`, `mapping_overlaps`, `describe_mapping` |
| `source_map` | `SourceMap { mappings }`; `empty_map`, `add_mapping`, `lookup`, `origin_of`, `file_of`, `entries`, `mapping_count`, `compose` |
| `render` | `render` (stable `gen->orig file` lines) and `parse_line` (the inverse) |
| `text` | Internal character-range scanning (documented as internal) |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all five namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`source_map`):

```noctivue
import @source_map
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import mapping
import source_map
import render
```

## Example

```noctivue
import mapping
import source_map
import render

fn main():
    var map = source_map::empty_map()
    match mapping::make_mapping(0, 10, 100, "src/main.nv"):
        Ok(entry):
            match source_map::add_mapping(map, entry):
                Ok(next): map = next
                Err(e): println(e)
        Err(e):
            println(e)
    match source_map::origin_of(map, 5):
        Some(origin): println("origin: {origin}")
        None: println("no mapping")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
origin of 5: 105
file of 25: src/main.nv
origin of 15: none
rendered:
0..10->100 src/main.nv
20..30->300 src/main.nv
composed origin of 5: 1005
```

## Semantics

- Generated ranges are half-open `[generated_start, generated_end)`: the
  start is included, the end excluded. `lookup(10)` finds a `10..20`
  mapping, `lookup(19)` finds it, `lookup(20)` does not.
- `make_mapping` rejects negative offsets, an inverted range
  (`generated_end < generated_start`), an empty file name, and a file name
  containing a newline. An empty range (`generated_start ==
  generated_end`) is allowed: it is an insertion point that contains no
  offset and never overlaps anything.
- `add_mapping` rejects a mapping that overlaps an existing generated
  range. Touching ranges (`0..5` then `5..10`) are accepted, and the result
  is always sorted by `generated_start` (equal starts keep insertion
  order).
- `lookup` returns `None` for a gap, `origin_of` projects inside the
  mapping (`original_start + offset - generated_start`), and `file_of`
  returns the mapping's file.
- `compose(outer, inner)` chains `generated -> middle` with
  `middle -> original`: each outer mapping is intersected with every inner
  mapping overlapping its middle range. Gaps compose to nothing. Both maps
  must describe one file chain (all mappings of a map share a file, and the
  two maps name the same file), otherwise the composition is rejected as
  incompatible - this models a same-file pipeline such as source ->
  formatted -> minified.
- `render` emits exactly `describe_mapping` per mapping, joined with
  `"\n"` and no trailing newline; the empty map renders as `""`.
  `parse_line` reads one line back. The file name runs to the end of the
  line and may contain spaces.

## Tests

    noct test

`tests/mapping_test.nv` covers construction and rejection, containment
boundaries and overlap. `tests/source_map_test.nv` covers sorted insert,
overlap rejection, inverted and negative ranges, boundary offsets, gaps,
origin/file projection and empty mappings. `tests/compose_test.nv` covers
full and partial overlap, offsets inside the inner map, gaps, empty maps and
file incompatibility. `tests/render_test.nv` covers stable output and the
`parse_line` round-trip. `tests/smoke_test.nv` checks the metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh value.
Fallible operations return `Result<T, String>` with a specific message -
overlapping ranges, negative or inverted mappings, incompatible files and
malformed lines are errors, never silent shadowing or rounding.

## Limitations

- A `Mapping` records where the original range starts, not where it ends:
  `origin_of` can project past the end of the original text.
- `compose` is defined for same-file chains only; a cross-file map has no
  field to check the intermediate identity against.
- `parse_line` accepts ASCII lines only: `String.length` counts UTF-8
  bytes while indexing counts characters, so non-ASCII input is rejected
  rather than guessed.
- `lookup` is a linear scan; maps are expected to hold a handful to a few
  thousand mappings.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
