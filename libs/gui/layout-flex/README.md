# gui_layout_flex

Row/column flex layout for the Noctivue GUI feature libraries: gap,
grow/shrink with bounds, main-axis justification, cross-axis alignment,
deterministic rounding, and explicit overflow reporting. It is deliberately
**renderer-free**: no drawing, window handles, or native widgets live here, and
no coordinate direction is assumed - a `Row` is "along the caller's horizontal
axis", a `Column` is "along its vertical axis".

Version `0.0.1` is a development release. The public surface is pre-stability.

## Public surface

`lib/main.nv` is the barrel: it re-exports seven namespaces, so a consumer can
`import gui_layout_flex` (or one module, e.g. `import gui_layout_flex::resolve`).

| Namespace | What it provides |
| --- | --- |
| `direction` | `Direction` (`Row`, `Column`) and `direction_name` |
| `item` | `FlexItem` (`basis`, `grow`, `shrink`, `minimum`, `maximum`) with `flex_item`, `fixed`, `flexible`, `valid_item` |
| `container` | `Justify` (`JustifyStart`, `JustifyCenter`, `JustifyEnd`, `JustifySpaceBetween`, `JustifySpaceAround`), `CrossAlign` (`CrossStart`, `CrossCenter`, `CrossEnd`, `CrossStretch`), `Alignment`, `Container`, `alignment`, `container`, `valid_container`, `justify_name`, `cross_name` |
| `sizing` | `main_axis_size`, `cross_axis_size` |
| `justify` | `justify(available, sizes, gap, mode) -> Result<[Int], String>`: start offsets |
| `align` | `CrossPlacement` with `align_cross(available, size, mode)` |
| `resolve` | `Placement` (`sizes`, `offsets`, `leftover`) with `resolve(available, container)` |

The `distribution` module is internal growth/shrink math; it is exported for
the linker but not re-exported by the barrel.

Variant names are prefixed (`JustifyStart`, `CrossStart`, ...) because
Noctivue's flat import namespace merges exported enum variants by name.

## Minimal example

```noctivue
import container
import justify

main():
    // Two 10-wide items with a 4 gap inside 100 of space.
    let offsets = justify::justify(100, [10, 10], 4, container::JustifySpaceBetween)
    match offsets:
        Ok(values):
            let second = values[1]
            println("{second}") // 90: the free space sits between the items
        Err(e):
            println(e)
```

`examples/minimal.nv` is the complete, runnable example covering rows,
columns, growing, shrinking, justification, cross alignment, and overflow:

    noct run examples/minimal.nv

Its output:

```text
row grown sizes: 10,62,20 offsets: 0,14,80 leftover: 0
row squeezed sizes: 10,4,8 offsets: 0,14,22 leftover: 0
space-around offsets: 16,63
cross center offset: 12 size: 16
cross stretch offset: 0 size: 40
directions: row, column
overflow: flex overflow: minimum sizes exceed available space
```

## Behavior

- **Items.** `basis` is the preferred main extent; `grow`/`shrink` are
  non-negative weights; `minimum`/`maximum` clamp the result. A `basis` outside
  its bounds is legal and clamped during resolution.
- **Resolution.** `resolve` subtracts the fixed gaps, clamps every basis,
  distributes surplus or deficit by weight, and reports leftover space when
  bounds stop distribution early. Remainder units use the largest-remainder
  method with ties to the lower index, so results are deterministic.
- **Overflow.** `resolve` returns `Err` when gaps alone exceed the available
  extent, when the sum of item minimums (plus gaps) exceeds it, or when the
  resolved sizes still exceed it because no item can shrink further. Sizes and
  offsets are never negative.
- **Justification.** `Start`, `Center`, `End`, `SpaceBetween`, and
  `SpaceAround` spend exactly the free space before, between, and after items;
  `Center` floors an odd remainder on the start side.
- **Cross alignment.** `align_cross` returns an offset and a size. `Stretch`
  fills the available extent; the other modes keep the requested size and
  reject one that does not fit.
- **Directions.** `Row` and `Column` share the same one-axis integer math in
  0.0.1; the direction labels which physical axis a renderer should use.

## Tests

    noct test

Five suites: item construction and bounds, justification modes and rounding,
cross alignment, full resolution (empty, single, grow/shrink, gap larger than
space, overflow, rounding, both directions, alignment modes, sizing), and a
smoke test of every linked module.

## Direct dependencies

| Package | Version | Tier | Why |
| --- | --- | --- | --- |
| `gui_widget_core` | `=0.0.2` | native | GUI foundation contract for consumers |
| `gui_layout_constraints` | `=0.0.1` | native | overflow-checked integer arithmetic |

Both are registry dependencies with exact versions; the lockfile records their
signed content hashes. There are no path or git dependencies.

## Ownership and error behavior

- Every value is immutable data. Operations return new values and there is no
  global state.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid items, negative gaps or extents, items that do not fit, and integer
  overflow are errors, never silent no-ops.
- Arithmetic is overflow-checked through `gui_layout_constraints::arithmetic`;
  huge operands return `Err` instead of wrapping.
- An empty container is valid (empty placement, all space left over), and zero
  available space is valid.

## Limitations (0.0.1)

- Integer extents only: no fractional or sub-pixel units.
- One axis at a time: `Placement` gives main-axis sizes and offsets, not 2D
  rectangles. `resolve` does not apply cross-axis alignment; call
  `align_cross` separately.
- No intrinsic measurement: the caller supplies sizes; this package does not
  measure text or widgets.
- `FlexItem` carries no cross-axis extent, so `cross_axis_size` and
  `align_cross` treat the cross extent as the (clamped) main extent.
- No wrapping, baseline alignment, order, or right-to-left/bottom-to-top
  awareness.
- Distribution is implemented locally rather than delegated to
  `gui_layout_constraints::solve`: in Noctivue's flat namespace, that module's
  `FlexItem` collides with this package's `FlexItem`, and matching its enums
  across modules is not supported. Only the arithmetic module is reused.
- Not published to a registry yet. This directory is a development package and
  a project commit does not publish it.
