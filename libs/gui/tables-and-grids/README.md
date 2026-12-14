# gui_tables_and_grids

Column and row definitions, sorting and selection state, cell semantics, and
self-contained virtualization hooks for the Noctivue GUI feature libraries. It
is deliberately **renderer-free**: no drawing, window handles, or native widgets
live here.

Version `0.0.1`. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports thirteen namespaces:

| Namespace | What it provides |
| --- | --- |
| `align` | `Align` (`Left`, `Center`, `Right`) and `align_name`, `align_from_name`, `all_aligns` |
| `column` | `Column` and its validation: `column`, `valid_column`, `validate_column`, `with_width`, `describe_column` |
| `row` | `Row` and its validation: `row`, `row_cell_count`, `valid_row`, `validate_row`, `cell_lines`, `join_lines`, `cell_text`, `describe_row` |
| `table` | `Table` plus construction, validation, and lookup: `empty_table`, `table_with_rows`, `valid_table`, `validate_table`, `column_count`, `row_count`, `table_is_empty`, `column_keys`, `row_ids`, `column_index`, `row_index`, `has_column`, `has_row`, `find_column`, `find_row`, `column_at`, `row_at`, `describe`, and the id-list helpers `contains_id`, `unique_ids`, `without_id`, `join_ids` |
| `sorting` | `compare_cell_values`, `sort_rows_with` (explicit direction), `sort_by` (toggling), `clear_sort`, `is_sorted_by` |
| `selection` | `select`, `toggle_selection`, `clear_selection`, `is_selected`, `selected_count`, `selection_ids`, `selected_rows`, `select_all`, `set_active`, `active_row` |
| `cells` | `cell`, `cell_at_key`, `cell_at`, `row_cells`, `column_values`, `set_cell`, `set_cell_lines` |
| `editing` | `add_row`, `remove_row`, `replace_row`, `resize_column`, `add_column`, `remove_column` |
| `virtualize` | `VisibleRows` and `visible_window`, `clamp_offset`, `row_offsets`, `row_offsets_scaled`, `visible_window_pixels`, `window_length`, `window_is_empty`, `window_contains`, `window_rows`, `window_describe` |
| `accessible` | `to_accessible_node` (table), `column_accessible_node`, `row_accessible_node` |
| `focus` | `row_widget_id`, `table_focus_ring`, `focused_row_id` |
| `grid` | `column_tracks`, `table_grid_spec`, `cell_placement` |

## Minimal example

```noctivue
import align
import main as tables

fn main():
    let columns: [tables::column::Column] = [
        match tables::column::column("name", "Name", 16, true, align::Left):
            Ok(value): value
            Err(e): panic("column: {e}"),
    ]
    var current = match tables::table::empty_table(columns):
        Ok(value): value
        Err(e): panic("table: {e}")
    println(tables::table::describe(current))
```

`examples/minimal.nv` is a complete, compiling example that builds a three-row
table, sorts it both ways, selects rows, computes a virtual window, reads a
cell, projects an accessibility node, and turns the columns into grid tracks:

    noct run examples/minimal.nv

Its output is deterministic:

```text
3 columns x 3 rows
asc: image,notes,data
desc: data,notes,image
selected: 2 active: data
window: [1, 3) rows=2
offsets: 4
image size: 204
table a11y: Table
tracks: 3
```

## Model

`Column` is `{ key, title, width, sortable, align }`. A key and title must be
non-empty and a width must be positive.

`Row` is `{ id, cells }` where `cells: [[String]]` holds one entry per column.
Each entry is a cell's text **lines**, so multi-line content survives; `cell`
joins them with newlines. A row id must be non-empty and the outer cell count
must equal the table's column count.

`Table` is `{ columns, rows, sort_key, sort_ascending, selection, active }`.
Validation is a whole-table scan with a first-error contract:

- every column is valid and column keys are unique;
- every row matches the column count and row ids are unique;
- the selection has no duplicates and names existing rows;
- `active` is empty or names an existing row;
- `sort_key` is empty or names a **sortable** column.

An empty table (no columns, no rows) is valid and is the identity for editing.

## Sorting

`sort_by(table, key)` rejects unknown keys and non-sortable columns, toggles
direction when `key` is already the sort key, and starts ascending for a new
key. `sort_rows_with(table, key, ascending)` is the same operation without the
toggle, for editing code that must preserve a direction.

Comparison is the language's `String` order: case-sensitive lexicographic
UTF-8 code unit order, where a proper prefix sorts first (`"app" < "apple"`).
The sort is stable: rows with equal cell text keep their previous relative
order. `compare_cell_values(a, b)` exposes the three-way comparison (-1, 0, 1).

## Selection and the active row

`selection` is an ordered, duplicate-free list of row ids. `select` is single
selection (it replaces the list), `toggle_selection` is multiple selection, and
`clear_selection` empties it. All three keep the active row meaningful:
`select` and `toggle_selection` make the named row active, `clear_selection`
leaves it alone. `selected_rows` returns selected rows in table order, not
selection order. The active row is the keyboard/pointer cursor and may be
unselected.

## Virtualization

`visible_window(table, offset, viewport_rows)` returns a half-open
`VisibleRows { start, end }`:

- a negative offset is 0 and an offset past the end is the row count;
- a negative viewport is empty;
- `end` never exceeds the row count, and `start <= end` always.

`row_offsets(table)` is the unit-height offset table `[0, 1, ..., n]`: row `i`
occupies `[offsets[i], offsets[i + 1])`. A renderer multiplies by its row
height, or uses `row_offsets_scaled(table, height)` /
`visible_window_pixels(table, scroll, viewport, height)`, which includes
partially visible rows. `window_rows` materializes a window (clamped), so a
large table never realizes more than the window asks for.

## Accessibility

`to_accessible_node(table, id, row_id)` projects the table as a `RoleTable`
node named `Table`, with a shape value. A non-empty `row_id` must exist and is
reported as focused/selected when it is the active/selected row.
`column_accessible_node` projects a `RoleColumnHeader` named by the column
title, and `row_accessible_node` projects a row as `RoleListItem` named by its
first non-empty cell (falling back to `row <id>`), with the row id as value.
The accessible role set has no dedicated row role, which is why rows are list
items.

## Focus and grid integration

Rows are child slots of the table's widget id (`row_widget_id`). 
`table_focus_ring(table_id, table)` builds a `gui_focus_management` ring over
the rows in current order, and `focused_row_id(table, ring)` maps the ring's
current index back to a row id.

`grid::column_tracks` turns each column width into a fixed
`gui_layout_grid` track; `table_grid_spec` adds one auto row track per table row
(an empty table is rejected because a grid needs at least one row); and
`cell_placement(row, column)` is a 1x1 placement address.

## Tests

    noct test

Nine focused suites cover the model, sorting, selection, cells, editing,
virtualization, accessibility, focus, and grid integration.

## Direct dependencies (0.0.1)

Registry packages, pinned exactly: `gui_widget_core =0.0.2`,
`gui_layout_grid =0.0.1`, `gui_focus_management =0.0.2`,
`gui_accessibility_tree =0.0.2`, all `native` tier.

`gui_data_binding` and `gui_virtualized_lists` are **not** dependencies:
they are separate feature packages under construction in parallel. The table
model is plain data, and the virtualization hooks are self-contained, so an
adapter can be added later without changing this package's core types.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing
  is global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  malformed columns, duplicate keys or ids, mismatched cell counts, dangling
  selection/active/sort references, unknown rows and columns, invalid widths,
  and out-of-range indexes are errors, never silent no-ops.
- Editing validates the input table first and returns a validated table; row
  edits re-apply the current sort, and removing the sorted column clears it.
- `is_selected` and `row_index`/`column_index` are queries: unknown ids are
  simply `false`/-1, while operations that *name* an unknown id fail.

## Limitations (0.0.1)

- No renderer, event loop, or native adapter; columns carry widths and
  alignment as data only.
- Row offsets assume a uniform row height. Variable-height rows need a
  renderer-supplied height list in a future version.
- The row model stores per-cell line lists; there is no per-line styling or
  rich text.
- `gui_data_binding` integration (view-model bindings) is a documented
  follow-up, as is feeding `gui_virtualized_lists` from `VisibleRows`.
- No column auto-sizing, filters, grouping, or pagination yet.

## Roadmap

`libs/ui` is updated last, after all feature packages have published versions.
Compatibility changes are documented here rather than promised as a stable
API.

## License

MIT.
