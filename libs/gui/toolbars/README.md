# gui_toolbars

Composable toolbar items, grouping, overflow metadata, activation state, and
accessible names for the Noctivue GUI feature libraries. It is deliberately
**renderer-free**: no drawing, window handles, pointer hit testing, or native
widgets live here.

Version `0.0.1` is pre-stability. It is built against `gui_widget_core`
`0.0.2` and `gui_button` `0.0.1`, both resolved from the package registry with
exact pins.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `item` | `ToolbarItemKind` (`Button`/`Toggle`/`Separator`/`Spacer`), `ToolbarItem`, `kind_name`, `kind_from_name`, `kind_is_interactive`, `kind_equal`, `overflow_item_id`, `validate_item`, `toolbar_item`, `toolbar_button`, `toolbar_toggle`, `toolbar_separator`, `toolbar_spacer`, `item_equal`, `item_describe` |
| `toolbar` | `Toolbar`, `ToolbarEvent`, `empty_toolbar`, `item_count`, `item_ids`, `toolbar_index`, `has_item`, `find_item`, `active_item`, `add_item`, `remove_item`, `set_enabled`, `activate`, `activate_key`, `clear_active`, `set_overflow`, `validate_toolbar`, `describe` |
| `layout` | `ToolbarRun`, `ToolbarLayout`, `group_runs`, `layout`, `layout_describe` |
| `accessible` | `ToolbarAccessibleRole`, `toolbar_role_name`, `ToolbarAccessibleNode`, `accessible_role`, `item_accessible_name`, `to_accessible_node`, `accessible_role_name`, `accessible_states` |

## Data model

`ToolbarItem` is plain data with six fields: `id`, `label`, `kind`, `enabled`,
`toggled`, and `group`. `group` is a free-form label; adjacent items that share
a non-empty group are one atomic run for overflow, and an empty group means the
item stands alone.

`Toolbar` is `items`, `active_id` (the last successfully activated item, or
`""`), and `overflow` (whether the layout may use the "more" indicator).

`ToolbarEvent` carries `activated` (the id that fired) and the updated
`toolbar`. Activating a `Button` only sets the active id; activating a `Toggle`
also flips its `toggled` flag.

`ToolbarLayout` is the split produced by `layout`: `visible` ids (the last one
is `more` when `has_overflow`), `overflowed` ids in toolbar order, and
`has_overflow`.

`ToolbarAccessibleNode` is the semantic projection of one item: widget id,
local role, never-empty name, `enabled`, `focusable`, and `pressed` (the toggle
state).

## Minimal example

```noctivue
import item
import toolbar

fn expect_item(value: Result<item::ToolbarItem, String>) -> item::ToolbarItem:
    match value:
        Ok(found): found
        Err(e): panic("expected item: {e}")

fn expect_toolbar(value: Result<toolbar::Toolbar, String>) -> toolbar::Toolbar:
    match value:
        Ok(found): found
        Err(e): panic("expected toolbar: {e}")

fn main():
    var bar = toolbar::empty_toolbar()
    bar = expect_toolbar(toolbar::add_item(bar, expect_item(item::toolbar_button("save", "Save", "file"))))
    bar = expect_toolbar(toolbar::add_item(bar, expect_item(item::toolbar_toggle("bold", "Bold", "format"))))
    let summary = toolbar::describe(bar)
    println("{summary}")
```

`examples/minimal.nv` is a complete, compiling example that builds a grouped
toolbar, activates a toggle, lays it out wide and narrow, and projects an item
into an accessible node:

    noct run examples/minimal.nv

Expected output:

```text
toolbar: toolbar(items=5,active=none,overflow=on): save[button,enabled,untoggled,group=file], print[button,enabled,untoggled,group=file], rule[separator,enabled,untoggled,group=file], bold[toggle,enabled,untoggled,group=format], italic[toggle,enabled,untoggled,group=format]
after bold: toolbar(items=5,active=bold,overflow=on): save[button,enabled,untoggled,group=file], print[button,enabled,untoggled,group=file], rule[separator,enabled,untoggled,group=file], bold[toggle,enabled,toggled,group=format], italic[toggle,enabled,untoggled,group=format]
wide: visible=[save,print,rule,bold,italic],overflowed=[],has_overflow=false
narrow: visible=[save,print,rule,more],overflowed=[bold,italic],has_overflow=true
a11y: name=Bold role=button states=[enabled,focusable,pressed]
```

## Layout rules

- Every item occupies the same `item_width`; the slot count is
  `available_width / item_width`, so no `slots * width` product can overflow
  `Int`.
- Exact fit is **not** overflow: when the item count equals the slot count,
  everything is visible.
- When items do not fit and overflow is enabled, one slot is reserved for the
  explicit `more` indicator and the visible row is a prefix of whole groups.
  The first group that does not fit sends itself and everything after it to
  overflow, preserving order.
- A group is never split across `visible` and `overflowed`.
- When items do not fit and overflow is disabled, layout returns an error
  instead of silently truncating.
- Zero available slots is an error when overflow would be needed: not even the
  indicator fits.

## Tests

    noct test

Seven contract files cover item validation, toolbar composition and
enablement, activation and toggle state, grouping runs and group-atomic
overflow, exact-fit/one-short/too-narrow/disabled overflow and overflow-safe
arithmetic, the accessible projection, and the package entry point.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` - `identity::WidgetId` for accessible nodes.
- `gui_button =0.0.1` - the button-semantics companion named by the package
  plan.

No `path:` or `git:` dependencies are used. `nestpkg.lock` records the full
transitive closure, so a fresh store resolves every module the suite imports.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing
  is global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  empty or reserved ids, missing labels, impossible static-item state,
  duplicate ids, unknown ids, activating a disabled or non-interactive item,
  unsupported activation keys, negative widths, zero item width, disabled
  overflow when items do not fit, and too-narrow rows are errors, never silent
  no-ops.
- Disabling the active item clears `active_id`, so an active id always names an
  enabled item.
- Enums are move-only in Noctivue. `ToolbarItem` carries a `ToolbarItemKind`,
  so passing an item to a function that consumes the kind can make the original
  value unusable afterwards; use the returned value. The tests build fresh
  items for each comparison for this reason.

## Limitations (0.0.1)

- No renderer, event loop, or native adapter. Layout is a metadata split, not
  measurement: it assumes uniform item widths and does not read font metrics.
- Overflow is modeled as the explicit `more` item only. Popup menu integration
  belongs to `gui_menus`, which is being built in parallel and is not a
  dependency here; wiring the overflow indicator to a menu is a `0.0.2`
  follow-up.
- Accessibility is a local semantic projection (`ToolbarAccessibleRole`), not
  `gui_accessibility_tree::AccessibleNode`. Bridging to that package requires a
  direct dependency and is a `0.0.2` follow-up.
- No drag reordering, keyboard roving focus, or item-specific widths; those
  belong to layout, focus, and docking packages.
- `gui_button` is declared but not imported by this package. Noctivue has one
  flat namespace per compilation, and `gui_button::button` exports `Button` and
  `describe`, which would merge with `ToolbarItemKind::Button` and
  `toolbar::describe`. `activate_key` keeps the same activation-key rule
  locally; adopting the full button state machine waits for qualified imports.

## Roadmap

- `0.0.2`: overflow-to-menu integration once `gui_menus` is published,
  accessibility-tree bridge, per-item widths, and the `gui_button` state
  machine once namespace qualification lands.

`libs/ui` is updated last, after all feature packages have published versions.
