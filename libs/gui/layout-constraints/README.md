# gui_layout_constraints

Geometry and constraint primitives for the Noctivue GUI feature libraries:
rectangles, insets, min/max bounds, alignment, overflow-safe arithmetic, and
deterministic constraint resolution. It is deliberately **renderer-free**: no
drawing, window handles, or native widgets live here, and it does not assume a
coordinate direction beyond the one a caller documents.

Version `0.0.1` is a foundation release. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports six namespaces:

| Namespace | What it provides |
| --- | --- |
| `arithmetic` | `max_int`, `min_int`, `checked_add`, `checked_subtract`, `checked_multiply`, `checked_sum`, `clamp` |
| `geometry` | `Point`, `Size`, `Rect`, and constructors/validators: `point`, `size`, `rect`, `valid_size`, `positive_size`, `require_size`, `valid_rect`, `require_rect`, `rect_size`, `rect_right`, `rect_bottom` |
| `insets` | `Insets` with `insets`, `insets_xy`, `insets_each`, `valid_insets`, `require_insets`, `horizontal`, `vertical`, `deflate_rect`, `inflate_rect` |
| `bounds` | `BoxConstraints` with `constraints`, `tight`, `loose`, `unbounded`, `valid_constraints`, `require_constraints`, `constrain_size`, `constrain_rect`, `deflate` |
| `align` | `Align` (`Start`, `Center`, `End`) with `align_name`, `align_offset`, `place` |
| `solve` | `FlexItem` with `flex_item`, `fixed`, `flexible`, `valid_item`, `distribute`, `resolve` |

## Minimal example

```noctivue
import bounds
import geometry

main():
    let limits = bounds::constraints(0, 320, 0, 200)
    let wanted = geometry::size(500, 120)
    match bounds::constrain_size(limits, wanted):
        Ok(limited):
            let width = limited.width
            let height = limited.height
            println("{width}x{height}")
        Err(e): panic("expected clamp: {e}")
```

`examples/minimal.nv` is a complete, runnable example covering all six
namespaces:

    noct run examples/minimal.nv

## Tests

    noct test

Five focused suites cover overflow-safe arithmetic, min/max clamping,
degenerate and negative sizes, inset application, alignment placement, and
deterministic distribution with remainders and zero available space.

## Direct dependencies

None. The package uses only core language features, so it can be published and
consumed without any other registry package. It does not depend on the native
GUI library or on `gui_widget_core`.

## Ownership and error behavior

- Every value is immutable data. Operations return new values; a `BoxConstraints`
  or `Rect` passed in is never mutated, and there is no global state.
- Fallible operations return `Result<T, String>` with a specific message.
  Invalid constraints (`maximum < minimum`), negative sizes or insets, inverted
  clamp ranges, and integer overflow are errors, never silent no-ops.
- Overflow is detected *before* the operation: `checked_add`,
  `checked_subtract`, and `checked_multiply` return `Err` for huge operands
  instead of wrapping around. There is no implicit saturation.
- Deflating a rectangle by more than its extent clamps the result to a zero
  extent; everything else (origin movement, extent growth) still fails loudly on
  overflow.
- `distribute` and `resolve` are fully deterministic. Remainder units go to the
  largest fractional remainders, ties to the lower index. When bounds make the
  target unreachable, sizes stay at their bounds and the unmatched space is left
  unassigned; callers can compare the sum instead of receiving a hidden
  adjustment.
- Zero-size rectangles are legal empty values; operations that need a positive
  extent (`positive_size`, or placement of a non-zero child) check explicitly.

## Limitations (0.0.1)

- Integer extents only: no fractional or sub-pixel units.
- No intrinsic measurement protocol: a caller supplies sizes; this package does
  not measure text or widgets.
- Alignment is per-axis (`Start`/`Center`/`End`); there is no 9-way enum and no
  right-to-left or bottom-to-top awareness (a renderer decides direction).
- `resolve` handles one flex-like row/column at a time; it does not compose
  multiple axes or produce positions, only sizes.
- Distribution leaves space unassigned when item bounds are exhausted; it does
  not report the leftover explicitly.
- Not published to a registry yet. This directory is a development package and
  a project commit does not publish it.

## Roadmap to 0.0.2

- Add an explicit leftover/free-space result to `resolve` and `distribute`.
- Add 9-way alignment and a direction-aware placement helper.
- Consider a measurement protocol (`measure(available) -> Size`) for widgets
  that negotiate constraints.
- Add property-style tests for determinism and for "sum of shares equals
  available unless bounds exhausted".
- Integrate as an optional dependency of `layout-flex`, `layout-grid`,
  `layout-docking`, and `gui-testing` once their contracts exist.
