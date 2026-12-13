# gui_layout_grid

Track-based grid layout for the Noctivue GUI feature libraries: track
definitions, placement, gaps, spanning, and constraint-aware measurement. It is
deliberately **renderer-free**: no drawing, window handles, or native widgets
live here. Values are plain immutable data and every fallible operation returns
an explicit `Result`.

Version `0.0.1` is a development release. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `tracks` | `TrackKind` (`Fixed(Int)`, `Auto()`, `Flex(Int)`), `Track`, `track`, `fixed_track`, `auto_track`, `flex_track`, `valid_track`, `track_kind_name`, `describe_track`, `fixed_extents`, `flex_weights`, `auto_flags`, `valid_tracks`, `describe_tracks` |
| `spec` | `GridSpec` with `grid_spec`, `valid_spec`, `require_spec`; `Placement` with `placement`, `valid_placement`, `require_placement`; `ChildMinimum` with `child_minimum`, `valid_child_minimum`; `Measure` with `measure_columns`, `measure_rows`; `Cell` with `cell`, `cell_rect`, `cell_right`, `cell_bottom`, `cell_contains` |
| `sizing` | `measure(spec, available_width, available_height, children_minimums)` |
| `positioning` | `place(measure, placement)` |

## Track model

- `Fixed(Int)` keeps its extent; the value must be `>= 0`.
- `Auto()` takes the largest child minimum that spans it.
- `Flex(Int)` splits the remaining space by weight; the weight must be `> 0`.

Constructors validate payloads, so an invalid track cannot be built through the
public API. Hand-built struct literals are re-checked by `valid_track` and
`require_spec`.

## Measurement

`measure` resolves each axis independently with overflow-checked integer
arithmetic:

1. `Fixed` tracks keep their extent.
2. `Auto` tracks take the largest child minimum that spans them. A child
   spanning several auto tracks contributes its full minimum to each one
   (conservative and deterministic).
3. Gaps are counted between tracks: `gap * (count - 1)`.
4. Remaining space is split across `Flex` tracks by weight with
   largest-remainder rounding; ties go to the lower track index.

`Measure.leftover_width` and `leftover_height` are signed: non-negative slack
when no flex track can absorb it, zero when flex tracks absorb everything, and
negative when fixed/auto minimums overflow the available extent. Rigid tracks
are never shrunk.

## Placement

`place` resolves a validated placement against a measurement. The grid origin
is the top-left corner `(0, 0)` with `y` growing downward; a renderer may map
that elsewhere. A span's extent is the sum of its track sizes plus one gap
between each pair of spanned tracks. Placements whose span leaves the measured
tracks are rejected, and every offset/extent sum is overflow-checked.

## Minimal example

```noctivue
import tracks
import spec
import sizing
import positioning

main():
    let column = tracks::fixed_track(80)
    let row = tracks::fixed_track(24)
    match column:
        Err(e): panic("track: {e}")
        Ok(column_track):
            match row:
                Err(e): panic("track: {e}")
                Ok(row_track):
                    let columns = [column_track]
                    let rows = [row_track]
                    match spec::grid_spec(columns, rows, 8, 4):
                        Err(e): panic("spec: {e}")
                        Ok(grid):
                            match sizing::measure(grid, 320, 100, []):
                                Err(e): panic("measure: {e}")
                                Ok(measurement):
                                    match spec::placement(0, 0, 1, 1):
                                        Err(e): panic("placement: {e}")
                                        Ok(address):
                                            match positioning::place(measurement, address):
                                                Err(e): panic("place: {e}")
                                                Ok(cell):
                                                    let width = cell.width
                                                    println("cell width: {width}")
```

`examples/minimal.nv` is a complete, runnable example:

    noct run examples/minimal.nv

Expected output:

```text
columns: 80,75,149
rows: 24,30
leftover: 0x42
cell: 88,0 232x24
```

## Tests

    noct test

Five focused suites cover track validation and summaries, grid/placement/
child-minimum/cell validation, fixed/auto/flex measurement with gaps, spanning
minimums, largest-remainder rounding and determinism, signed leftover,
overflow-checked arithmetic, span extents including inner gaps, out-of-range
placements, invalid input, and the `lib/main.nv` barrel re-exports.

## Direct dependencies

| Package | Version | Why |
| --- | --- | --- |
| `gui_layout_constraints` | `=0.0.1` | Overflow-checked arithmetic, `geometry::Rect` for `cell_rect`, and deterministic largest-remainder distribution |
| `gui_widget_core` | `=0.0.2` | The foundation widget contract; its `constraints` adapter is the distribution entry point |

Both are registry dependencies with the native tier (`nestpkg.nvpm` +
`nestpkg.lock`). No `path:` or `git:` dependency is used.

## Ownership and error behavior

- Every value is immutable data. Operations return new values; inputs are never
  mutated and there is no global state.
- Fallible operations return `Result<T, String>` with a specific message.
  Negative track extents, non-positive flex weights, negative gaps, empty track
  lists, bad placements/spans, negative child minimums, child placements outside
  the grid, negative available extents, and integer overflow are errors, never
  silent no-ops.
- Arithmetic overflow is detected before it happens: track sums, gap products,
  span offsets, and span extents return `Err` instead of wrapping.
- Measurement is fully deterministic. Largest-remainder ties go to the lower
  track index, so the same inputs always produce the same sizes.

## Limitations (0.0.1)

- Integer extents only: no fractional or sub-pixel units.
- No intrinsic measurement protocol: callers supply child minimums; this
  package does not measure text or widgets.
- Auto sizing is conservative for spanning children: the full minimum reaches
  every auto track the child spans instead of being split.
- No alignment within cells, no direction awareness, and no implicit row
  ordering; a caller chooses placements.
- One measurement per axis: no min/max track bounds beyond fixed/auto/flex.
- Not published to a registry yet. This directory is a development package and
  a project commit does not publish it.
