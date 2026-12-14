# gui_charts_widgets

Data-series model, axes, legends, accessible data summaries, and deterministic
plot geometry for the Noctivue GUI feature libraries. It is deliberately
**renderer-free**: no drawing, window handles, or platform widgets live here. A
renderer reads the returned pixels, cells, segments, and tokens and decides how
to paint them.

Version `0.0.1` is a development release. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports seven namespaces. A consumer can import the whole
package (`import gui_charts_widgets`) or one module
(`import gui_charts_widgets::model`).

| Namespace | What it provides |
| --- | --- |
| `model` | `ChartKind` (`Line`, `Bar`) with `kind_name`/`kind_from_name`; `DataPoint`, `point`; `DataSeries`, `SeriesSet`; validation and helpers: `valid_points`, `series`, `require_series`, `series_set`, `point_count`, `x_values`, `y_values`, `first_point`, `last_point`, `min_y`, `max_y`, `last_y`, `series_count`, `series_names`, `find_series`, `all_x_values`, `all_y_values`, `total_points` |
| `axes` | `Axis` with `axis`, `valid_axis`, `require_axis`, `axis_span`, `axis_contains`, `axis_clamp`, `axis_ticks`, `auto_axis`, `axis_from_series`, `axis_from_series_values`, `describe_axis` |
| `plot` | `PlotArea` with `plot_area`, `valid_plot_area`, `require_plot_area`; `Pixel`, `pixel`; overflow-safe `scale`; `plot_x`, `plot_y`, `plot_point` |
| `marks` | `Cell`, `cell`, `bar_rect`; `Segment`, `segment`, `line_segments` |
| `legend_entries` | `LegendEntry`, `Legend`, `series_color_tokens`, `color_token_for`, `legend`, `legend_model`, `legend_from_entries`, `legend_count`, `legend_names` |
| `summary` | `series_summary`, `data_summary`, `describe`, `describe_point` |
| `a11y` | `to_accessible_node`, `to_accessible_node_at` |

## Minimal example

```noctivue
import gui_charts_widgets
import gui_theme_engine::theme

fn main():
    let first = model::point(0, 12)
    let second = model::point(1, 18)
    let points = [first, second]
    let series_result = model::series("revenue", points)
    match series_result:
        Err(e):
            panic("series: {e}")
        Ok(revenue):
            let set_result = model::series_set([revenue])
            match set_result:
                Err(e):
                    panic("set: {e}")
                Ok(set):
                    let axis_result = axes::axis_from_series(set, 4)
                    match axis_result:
                        Err(e):
                            panic("axis: {e}")
                        Ok(axis):
                            let light = theme::light_theme()
                            let entries = legend_entries::legend(set, light)
                            let text = summary::data_summary(set)
                            let axis_text = axes::describe_axis(axis)
                            println(text)
                            println(axis_text)
                            println(entries[0].color_token)
```

`examples/minimal.nv` is a complete runnable example covering all seven
namespaces:

    noct run examples/minimal.nv

## Coordinate system

- Plot areas are integer pixel rectangles with a positive width and height.
  Their `x`/`y` origin is the top-left corner, matching screen space.
- The x axis maps left to right. The y axis is **inverted**: the data minimum
  maps to the bottom row and the maximum to the top row.
- Axis extremes map to the first and last pixel of an area (a one-pixel area
  has one coordinate pair). Values outside the axis **clamp** to the nearest
  edge; they are never dropped and never wrap around.

## Error and overflow behavior

- Fallible constructors return `Result<T, String>` with a specific message:
  empty series name, empty points, non-increasing x, duplicate series names,
  degenerate axes, non-positive tick counts, non-positive plot extents, bar
  index out of range, and unrepresentable spans are errors, never silent
  no-ops.
- Hand-built values are re-checked by `require_*` functions; public struct
  fields are data, not a proof of validity.
- All geometry is overflow-safe. `scale` computes `floor(value * extent / span)`
  by walking the bits of the extent with a running quotient/remainder, so no
  intermediate product can overflow. Axis spans that do not fit an `Int` are
  rejected with an explicit error instead of wrapping.
- `Int` is Noctivue's finite signed 64-bit integer, so points cannot hold NaN
  or infinity.

## Ownership

Every value is immutable data and every operation returns a new value; there is
no global state. Values that contain lists or enums (`SeriesSet`, `Legend`,
`Theme`) follow Noctivue's move-only semantics: prefer using each composite once
per call chain, or rebuild it, when working with a toolchain that enforces
moves. The library itself never mutates an argument.

## Direct dependencies

Registry packages only, no path or git dependencies:

- `gui_widget_core` `=0.0.2` (widget identity for accessible nodes)
- `gui_layout_constraints` `=0.0.1` (overflow-checked arithmetic)
- `gui_theme_engine` `=0.0.1` (legend color tokens)
- `gui_accessibility_tree` `=0.0.2` (accessible node projection)

## Tests

    noct test

Seven focused suites cover the data model (duplicate series, unsorted points,
empty inputs), axes (degenerate ranges, even and uneven ticks, nice ranges,
negative and flat values, overflowing spans), plot geometry (mapping extremes,
clamping, y inversion, one-pixel areas, extreme values), marks (band tiling,
baselines, negative bars, single-point lines), legends (token cycling and theme
fallback), summaries (exact text and plurals), and the accessibility node.

## Data binding follow-up

Series take plain values. Binding them to widgets, observable state, or live
view models is the job of `gui_data_binding`, which is built separately and is
**not** a dependency of this package. A future adapter can turn bound values
into `DataSeries` without changing this package's geometry.

## Limitations (0.0.1)

- Integer pixels only: no sub-pixel or fractional coordinates.
- No renderer, text measurement, hit testing, tooltips, or interaction state:
  those belong to a renderer or a higher-level chart widget package.
- `bar_rect` lays out one category band at a time; it does not stack or group
  multiple series.
- `line_segments` connects points in stored order; it does not smooth, fill, or
  detect self-intersections.
- Legends carry theme token names, not resolved RGBA colors; a renderer
  resolves them through `gui_theme_engine::resolve`.
- The accessibility projection is one image node; it does not expose per-point
  children or live-region behavior.
- Not published to a registry yet. This directory is a development package and
  a project commit does not publish it.

## Roadmap to 0.0.2

- Optional `gui_data_binding` adapter once that package is published.
- Stacked and grouped bar layouts with explicit series offsets.
- Axis label formatting (units, compact large numbers) as pure functions.
- Per-point accessible children and a deterministic snapshot helper.
- Property-style tests for scale exactness and band tiling.
