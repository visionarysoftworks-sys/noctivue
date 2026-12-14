# gui_virtualized_lists

Keyed item sources, visible-range calculation, stable selection, bounded
realization, and clamped scroll state for virtualized list widgets in the
Noctivue GUI feature libraries. It is deliberately **renderer-free**: no
widgets, windows, drawing, or event loop live here.

Version `0.0.1` is the first release. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports nine namespaces:

| Namespace | What it provides |
| --- | --- |
| `item_source` | `ItemSource` (count + unique stable keys): `empty_source`, `source_from_keys`, `validate_source`, `source_count`, `source_keys`, `source_is_empty`, `key_at`, `index_of_key`, `source_contains_key`, `source_describe` |
| `extent_model` | `ExtentModel` (uniform `item_extent`/`gap` or per-item `extents`): `extent_model`, `variable_extent_model`, `validate_extent_model`, `model_is_uniform`, `extent_at`, `offset_of`, `content_extent`, `index_at_offset`, `first_index_at_or_after`, `extent_describe` |
| `viewport` | `Viewport` and half-open `VisibleRange`: `viewport`, `validate_viewport`, `empty_range`, `range_at`, `visible_range`, `visible_count`, `is_visible`, `range_is_empty`, `range_equal`, `validate_range`, `clip_range`, `viewport_describe`, `range_describe` |
| `selection` | `Selection` (ordered keys + index projection + anchor/active): `empty_selection`, `validate_selection`, `selection_from_indices`, `select`, `toggle`, `extend_selection`, `clear_selection`, `selected_indices`, `selected_keys`, `selection_count`, `selection_is_empty`, `selection_has_key`, `reconcile`, `selection_describe` |
| `realization` | `Realization` (exact realized range + keys): `bounded_realize`, `realized_keys`, `realization_count`, `realization_describe` |
| `scrollable` | `ScrollableState` (offset, content, viewport): `max_offset`, `validate_scrollable`, `scrollable_state`, `scrollable_at`, `scroll_by`, `scroll_to`, `ensure_visible`, `scroll_to_start`, `scroll_to_end`, `scroll_range`, `scroll_describe` |
| `wheel` | Wheel event mapping from `gui_event_routing::event`: `wheel_delta`, `wheel_scroll` |
| `focus` | Focus-ring bridge: `focus_index`, `focused_index`, `focus_within` |
| `reactive` | Observable publication: `offset_observable`, `selection_observable`, `publish_offset`, `publish_selection`, `updated_offset`, `updated_selection` |

## Design notes

### Identity is a key, position is an index

`ItemSource` carries a count and one unique, non-empty key per item. Every
stateful structure (selection, reconciliation, realization output) speaks
keys, so insertions, removals, and reordering cannot silently retarget an
operation. `key_at` and `index_of_key` convert in both directions with
specific errors for malformed sources and out-of-range indices.

### Ranges are half-open

`VisibleRange { start, end }` includes `start` and excludes `end`. `visible_count`
is `end - start` (an inverted range counts as empty), `is_visible` is a single
bounds check, and `clip_range` intersects with `[0, count)` without ever
producing an inverted range.

### Extents are uniform or variable

A uniform `ExtentModel` has no per-item list and is count-agnostic; a variable
one holds exactly one non-negative extent per item. `gap` separates adjacent
items. Offsets are stride-grid prefix sums computed with
`gui_layout_constraints::arithmetic`, so overflow is an error rather than a
wrap. `index_at_offset` and `first_index_at_or_after` are binary searches over
the prefix sums for variable models.

### Visible ranges clip overscan at both ends

`visible_range` computes the first item not entirely before the viewport offset
and the first item starting at or after the far edge, then expands by
`overscan`. The start is clipped at zero; the end is clipped to the item count
for variable models. A uniform model has no count, so callers clip it with
`clip_range` before realization. Items that merely touch an edge are excluded,
and a zero-height viewport has an empty raw range.

### Realization is bounded

`bounded_realize` clips the requested range to the source, takes at most
`max_items` keys, and reports the range it actually realized. It can never
return a key outside the requested range or past the source, and the cap always
truncates from the start of the range.

### Selection survives a source edit

A `Selection` keeps an ordered key snapshot next to its index projection.
`reconcile` drops keys that no longer exist, keeps the surviving relative
order, and recomputes indices, anchor, and active item. This is why the
reconcile signature only needs the new source: the identities were carried in
the selection itself.

### Scroll state is always clamped

`offset` lives in `0..max(0, content_extent - viewport_extent)`. `scroll_by`
clamps after a checked addition (an overflowing delta clamps to the end it
points at); `scroll_to` and `ensure_visible` project an item through the extent
model and then clamp. `ensure_visible` aligns an item taller than the viewport
to its top edge.

## Minimal example

`examples/minimal.nv` is a complete, compiling example:

```noctivue
let source = expect_source(item_source::source_from_keys(["alpha", "beta", "gamma", "delta", "epsilon", "zeta"]))
let model = expect_model(extent_model::variable_extent_model([24, 32, 28, 24, 40, 20], 4))
let window = expect_viewport(30, 80)
let range = expect_range(viewport::visible_range(window, model, 1))
```

Output:

    range: [0,5)
    realized: range=[0,3) items=[alpha,beta,gamma]
    selection: selected=[1,3] anchor=3 active=3 keys=[beta,delta]
    scroll: offset=108 content=188 viewport=80

Run it from the package root:

    noct run examples/minimal.nv

## Tests

    noct test

The suite covers empty and single-item sources, duplicate and empty keys,
malformed counts, uniform and variable extents, prefix-sum overflow, binary
search edges, overscan clipping at both ends, zero-height viewports, range
clipping, key-stable selection reconciliation after reorder/removal/reinsertion,
bounded realization, scroll clamping and overflow, wheel mapping, focus-ring
bounds, and reactive publication.

## Direct dependencies (0.0.1)

Registry packages, pinned exactly: `gui_widget_core =0.0.2`,
`gui_layout_constraints =0.0.1`, `gui_reactive_state =0.0.1`,
`gui_event_routing =0.0.1`, `gui_focus_management =0.0.2`. Tier: native.

`gui_focus_management` pulls `gui_accessibility_tree` transitively through the
lockfile; this package does not import it.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  malformed sources, negative extents or counts, inverted ranges, negative
  overscan or caps, out-of-range indices, arithmetic overflow, non-wheel
  events, and ring misses are errors, never silent no-ops.
- `ScrollableState` mutations clamp by contract; constructors validate instead
  of repairing.
- Descriptions (`*_describe`) are stable and field-complete for logs and exact
  assertions.

## Limitations (0.0.1)

- No renderer, no widget tree, no event loop. The wheel and focus modules are
  adapters over the foundation values.
- `Selection` stores an extra ordered key snapshot (`keys`) beside the
  contract's `selected`/`anchor`/`active` fields. Without it, reconciliation
  after a source edit could not be key-stable with only the new source.
- A variable extent model with no items canonicalizes to the uniform zero
  model; an empty list has nothing to measure.
- A uniform extent model is count-agnostic, so `visible_range` cannot clip its
  end. Use `clip_range` or let `bounded_realize` do it.
- Extent models are rebuilt when item extents change; there is no incremental
  prefix-sum cache.
