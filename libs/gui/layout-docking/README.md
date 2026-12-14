# gui_layout_docking

Dock regions, split ratios, resizing constraints, tab groups, and serializable
layout state for the Noctivue GUI feature libraries. It is deliberately
**renderer-free**: a region is a plain rectangle, and the caller decides how to
draw it. There are no window handles, no native widgets, and no assumed
coordinate direction beyond "x grows right, y grows down" for the rectangle
projection.

Version `0.0.1` is a development release. The public surface is pre-stability.

## Public surface

`lib/main.nv` is the barrel: it re-exports every namespace, so a consumer can
`import gui_layout_docking` (or one module, e.g. `import gui_layout_docking::regions`).

| Namespace | What it provides |
| --- | --- |
| `side` | `DockSide` (`Left`, `Right`, `Top`, `Bottom`, `Center`) with `side_name`, `side_from_name`, `side_is_horizontal`, `side_is_vertical`, `side_rank` |
| `node` | `DockNode` (`id`, `side`, `ratio`, `min_extent`, `visible`, `tabs`, `active_tab`) with `dock_node`, `valid_node`, `node_tab_count`, `node_has_tab` |
| `layout` | `DockLayout` (`nodes`, `focused`) with `empty_layout`, `node_count`, `layout_ids`, `find_node`, `has_node`, `node_index`, `focused_node`, `side_nodes`, `require_layout`, `valid_layout`, `add_node`, `remove_node`, `focus_node`, `clear_focus` |
| `tabs` | `activate_tab`, `add_tab`, `close_tab`, `active_tab_name` |
| `ratio` | `side_ratio_total`, `set_ratio`, `resize_by` |
| `regions` | `DockRegion` (`node_id`, `x`, `y`, `width`, `height`) with `regions`, `region_rect`, `region_contains`, `region_at` |
| `serialize` | `serialize`, `deserialize` (versioned `docking-v1` text) |
| `summary` | `describe` |
| `hit` | `pointer_region`, `pointer_node` |
| `share` | `split_extent`: deterministic largest-remainder integer sharing |
| `bridge` | `node_properties`: a dock node as `gui_widget_core` typed properties |

## Minimal example

```noctivue
import layout
import node
import regions
import side

fn expect_node(result: Result<node::DockNode, String>) -> node::DockNode:
    match result:
        Ok(value): value
        Err(e): panic(e)

fn expect_layout(result: Result<layout::DockLayout, String>) -> layout::DockLayout:
    match result:
        Ok(value): value
        Err(e): panic(e)

main():
    let left = expect_node(node::dock_node("files", side::Left, 250, 0, true, ["tree"], 0))
    let dock = expect_layout(layout::add_node(layout::empty_layout(), left))
    match regions::regions(dock, 800, 600):
        Ok(placed):
            for region in placed:
                println("{region.node_id}: {region.x},{region.y} {region.width}x{region.height}")
        Err(e):
            panic(e)
```

`examples/minimal.nv` is the complete, runnable example (an IDE-like frame
with four panels, region projection, pointer hit testing, splitter resizing,
and a serialize/deserialize round trip):

    noct run examples/minimal.nv

Its output:

```text
docking nodes=4 focused=explorer; center editor ratio=500 min=200 visible tabs=main.nv|lib.nv active=1; left explorer ratio=220 min=120 visible tabs=Files|Search active=0; right inspector ratio=180 min=100 visible tabs=Inspector active=0; bottom terminal ratio=250 min=80 visible tabs=Terminal|Problems active=0
region explorer: 0,0 211x640
region inspector: 787,0 173x640
region terminal: 211,480 576x160
region editor: 211,0 576x480
pointer hits explorer
left per-mille after resize: 178
serialized:
docking-v1
focused explorer
node editor center 500 200 1 1 2 main.nv lib.nv
node explorer left 178 120 1 0 2 Files Search
node inspector right 180 100 1 0 1 Inspector
node terminal bottom 250 80 1 0 2 Terminal Problems
docking nodes=4 focused=explorer; center editor ratio=500 min=200 visible tabs=main.nv|lib.nv active=1; left explorer ratio=178 min=120 visible tabs=Files|Search active=0; right inspector ratio=180 min=100 visible tabs=Inspector active=0; bottom terminal ratio=250 min=80 visible tabs=Terminal|Problems active=0
```

## The layout model

- **Sides.** `Left` and `Right` measure their ratio along the width; `Top` and
  `Bottom` along the height; `Center` takes the remaining middle area.
- **Ratio.** `ratio` is per-mille (`0..=1000`) of the axis a side measures. A
  side's band extent is the sum of its visible nodes' ratios; the opposite side
  on the same axis and the center share the remaining per-mille. The ratios on
  one axis may never exceed 1000.
- **Stacking.** Nodes on one side stack along the band (Left/Right vertically,
  Top/Bottom horizontally) and split it by ratio; all-zero ratios split
  equally. With one node per side the ratio directly sizes the band.
- **Minimum extent.** `min_extent` is the smallest band extent a node accepts
  (width for Left/Right/Center, height for Top/Bottom). `regions` grows a band
  into the center remainder to honor it and returns an error when that is
  impossible. `resize_by` clamps to it.
- **Region projection.** Left and Right columns span the full height; Top and
  Bottom rows span the width left between those columns; Center fills the
  rest. Gaps are zero, and the column extents sum to `available_width` while
  the row extents sum to `available_height`.
- **Tabs.** Every node has at least one tab. `close_tab` on the last tab
  removes the node, and closing the active tab keeps a neighbour active.

## Ratios and resizing

- `set_ratio(layout, id, ratio, available)` sets one node's ratio and
  renormalizes the other visible nodes on the same side to a combined total of
  `1000 - ratio`, so the side totals exactly 1000. Weighted by their current
  ratios, ties by node order. When `available` is positive, each node keeps at
  least the ratio its `min_extent` needs; `0` skips that floor. A side with no
  siblings keeps the requested ratio.
- `resize_by(layout, side, delta, available)` moves one edge splitter by a
  pixel delta. The side's ratios are rescaled together; the new total is
  clamped so every node keeps its minimum and the opposite side keeps its
  ratios. A delta that clamps away returns the layout unchanged, and `Center`
  is rejected because it has no edge splitter.
- All rounding is the largest-remainder method with ties by node order, and
  every multiplication is overflow-checked through
  `gui_layout_constraints::arithmetic`.

## Serialization

`serialize` is total and produces a stable, versioned text form:

```text
docking-v1
focused <escaped-id>
node <id> <side> <ratio> <min> <0|1> <active> <tab-count> <tab>...
```

An empty focus is the bare `focused` record. Backslash, space, newline, tab,
and carriage return are escaped as `\\`, `\s`, `\n`, `\t`, `\r`. `deserialize`
is strict: unknown records, bad escapes, non-canonical integers (sign, leading
zero), duplicate or unsorted ids, a wrong tab count, an out-of-range tab index,
or a focused id that names no node are all rejected with a specific message.

## Tests

    noct test

Twelve suites: sides, node construction, layout lifecycle, tab lifecycle,
ratio renormalization and resizing, region geometry and hit testing,
serialization round trips and corruption, summary text, pointer hit testing,
integer sharing, the widget-property bridge, and a smoke test that links every
namespace.

## Direct dependencies

| Package | Version | Tier | Why |
| --- | --- | --- | --- |
| `gui_widget_core` | `=0.0.2` | native | typed widget properties in the `bridge` namespace |
| `gui_layout_constraints` | `=0.0.1` | native | overflow-checked arithmetic and rectangle values |
| `gui_layout_flex` | `=0.0.1` | native | deterministic main-axis offsets for stacked regions |
| `gui_event_routing` | `=0.0.1` | native | normalized pointer events for hit testing |

All are registry dependencies with exact versions; the lockfile records their
signed content hashes. There are no path or git dependencies.

## Ownership and error behavior

- Every value is immutable data. Operations return new values and there is no
  global state.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid nodes, duplicate ids, out-of-range tabs, impossible minimum extents,
  ratio overflow, malformed serialized text, and integer overflow are errors,
  never silent no-ops.
- `serialize`, `describe`, `clear_focus`, and the region hit tests (`region_contains`,
  `region_at`) are total. `region_at` returns `None` for a miss.
- `DockLayout` is a public struct, so every fallible entry point re-validates it
  with `require_layout`: nodes sorted by strictly ascending id, valid nodes, and
  a focused id that exists (or no focus).

## Limitations (0.0.1)

- Integer extents only: no fractional or sub-pixel units.
- One level of docking: nodes belong to one of five sides. There is no nested
  split tree inside a side, no floating windows, and no drag-to-dock gesture
  model (`hit` only maps a pointer to a node id).
- A node's `min_extent` constrains its band axis only; stacked extents along the
  other axis are purely ratio-driven.
- Ratios serve double duty: a side's total sets its band extent and the
  individual ratios split the band among its nodes.
- The `bridge` namespace is a metadata projection only; it does not create or
  render widgets.
- Not published to a registry yet. This directory is a development package and
  a project commit does not publish it.
