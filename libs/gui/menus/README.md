# gui_menus

Menu, submenu, and item models for the Noctivue GUI feature libraries:
validated entry trees, open/close state, an active entry, an open-submenu path,
pointer and keyboard navigation, activation and dismissal outcomes, checked
toggling, accessibility projection, and a deterministic description. It is
deliberately **renderer-free**: no drawing, window handles, native menu
handles, or hit testing live here.

Version `0.0.1` is pre-stability. It is built against `gui_widget_core`
`0.0.2`, `gui_event_routing` `0.0.1`, `gui_focus_management` `0.0.2`, and
`gui_accessibility_tree` `0.0.2`.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `item` | `MenuItemKind`, `MenuItem`, `MenuItems`, `menu_entry`, `kind_name`, `kind_from_name`, `item`, `check_item`, `submenu_item`, `separator`, `with_enabled`, `with_checked`, `with_label`, `with_children`, `is_action`, `is_submenu`, `is_separator`, `is_focusable`, `child_count`, `find_in_level`, `find_item`, `contains_item`, `index_of`, `ids_preorder`, `focusable_ids`, `first_focusable`, `last_focusable`, `checked_of`, `enabled_of`, `menu_item`, `validate_items` |
| `menu` | `Menu`, `MenuEvent`, `empty_menu`, `with_items`, `has_active`, `depth`, `menu_is_empty`, `path_key`, `path_contains`, `current_items`, `active_item`, `active_index`, `open_menu`, `close_menu`, `navigate_next`, `navigate_previous`, `navigate_first`, `navigate_last`, `clear_active`, `set_active`, `navigate_into`, `navigate_out`, `activate`, `apply_event`, `menu_event_name`, `toggle_checked`, `is_checked`, `describe` |
| `input` | `KeyOutcome`, `key_outcome`, `handle_key_event`, `handle_key_name`, `handle_key` |
| `a11y` | `to_accessible_node`: role `RoleMenuItem`, the accessible name, and the enabled/focusable/checked/expanded states |

The core model is three values:

- `MenuItem` - `id`, `label`, `kind` (`Item`, `Separator`, or `Submenu`),
  `enabled`, `checked`, and nested `children`.
- `Menu` - the entry tree `items`, an `open` flag, the highlighted `active_id`
  (empty when nothing is active), and `path`, the chain of open submenu ids from
  the root level inwards.
- `MenuEvent` - `Invoked(id)`, `SubmenuOpened(id)`, or `Closed`.

## Validation

`validate_items` walks the whole tree and fails closed with a specific message
when:

- a non-separator has an empty id or label;
- a submenu has no children;
- a plain item or a separator has children;
- two non-empty ids repeat anywhere in the tree.

It returns `MenuItems` (the checked entries), and `menu_item` validates one
entry's subtree. `with_items` only accepts a menu whose tree validates.

## Navigation and activation

Navigation stays inside the current submenu level, skips separators and
disabled entries, and wraps at both ends:

- `navigate_next` / `navigate_previous` move the highlight; from nothing they
  select the first / last focusable entry.
- `navigate_first` / `navigate_last` jump to the ends.
- `set_active` highlights one entry and rejects unknown, separator, and
  disabled ids.
- `navigate_into` opens the active submenu and highlights its first focusable
  child; `navigate_out` closes the innermost submenu and restores its entry.
- `open_menu` returns to the root level; `close_menu` clears active and path.

`activate` is a pure query: a plain item reports `Invoked`, a submenu reports
`SubmenuOpened`, and an empty id reports `Closed`. `apply_event` performs the
outcome: invocation dismisses, a submenu event enters, and a closure leaves the
current level (or dismisses at the root).

## Keyboard mapping

`handle_key` and `handle_key_event` map normalized events (`handle_key_name`
takes an already-decoded key string):

| Key | Effect |
| --- | --- |
| Up / Down | previous / next focusable entry, wrapping |
| Home / End | first / last focusable entry |
| Right | activate the active entry (open its submenu) |
| Left | close the innermost submenu |
| Enter / Space | activate the active entry |
| Escape | close the innermost submenu, or dismiss at the root |
| Tab / Shift+Tab | next / previous, via the focus package's traversal direction |
| anything else | unchanged |

Only key-down and key-repeat act; key-up, non-keyboard events, and unknown keys
leave the menu unchanged. `handle_key_event` additionally reports the raised
`MenuEvent`, so callers can tell what Enter invoked. Activating a check item
reports `Invoked` and dismisses; it does **not** flip `checked` - call
`toggle_checked` when the item is checkable.

## Minimal example

```noctivue
import gui_event_routing::event
import item
import menu

main():
    let entries: [item::MenuItem] = [
        item::item("new", "New"),
        item::separator(),
        item::check_item("wrap", "Wrap", false),
    ]
    match menu::with_items(entries):
        Ok(opened):
            let next = menu::navigate_next(menu::open_menu(opened))
            println(menu::describe(next))
        Err(e):
            panic("invalid menu: {e}")
```

`examples/minimal.nv` is a complete, compiling example that drives a File menu
with the keyboard, enters a submenu, toggles a check item, applies an activation
outcome, and builds an accessible node:

    noct run examples/minimal.nv

Expected output:

```text
menu open=true active=new path=-
* item new New
item open Open
separator
submenu recent Recent children=2
  item recent-report report.txt
  item recent-notes notes.md
item wrap Wrap
item export Export disabled
menu open=true active=recent-report path=recent
item new New
item open Open
separator
submenu recent Recent children=2 open
  * item recent-report report.txt
  item recent-notes notes.md
item wrap Wrap
item export Export disabled
wrap checked: true
outcome: invoked:new
menu open=false active=- path=-
item new New
item open Open
separator
submenu recent Recent children=2
  item recent-report report.txt
  item recent-notes notes.md
item wrap Wrap checked
item export Export disabled
a11y: Wrap [enabled,visible,focusable,checked]
```

## Tests

    noct test

Nine contract files cover the item model and validation (duplicates, empty
ids, submenu without children, item/separator with children), navigation
skipping and wrapping, level isolation, submenu enter/exit and nesting,
activation and applied outcomes, keyboard mapping and dismissal, checked
toggling, the accessibility projection, the exact description, and the package
entry point.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` - `identity::WidgetId` for the accessibility node.
- `gui_event_routing =0.0.1` - normalized `Event`, `KeyEvent`, and
  `key_payload` for the keyboard adapter.
- `gui_focus_management =0.0.2` - `traversal::traversal_direction` and
  `direction_name` for Tab / Shift+Tab.
- `gui_accessibility_tree =0.0.2` - `role::AccessibleRole`,
  `node::AccessibleStates`, and `node::AccessibleNode`.

No `path:` or `git:` dependencies are used. `nestpkg.lock` records the full
transitive closure (seven packages), so a fresh store can resolve every module
the suite imports.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing
  is global or implicitly shared. Menus are threaded by reassignment:
  `current = menu::navigate_next(current)`.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid trees, activating a separator or disabled entry, opening a non-submenu,
  entering a disabled or childless submenu, highlighting an unreachable id, and
  toggling a non-checkable entry are errors, never silent no-ops.
- Navigation is total: an empty menu or a level with no focusable entry leaves
  the menu unchanged instead of failing.
- `handle_key` never panics on unknown keys; it only errors on malformed menu
  state.

## Limitations (0.0.1)

- No renderer, event loop, or native adapter. Pointer interaction is modeled by
  `set_active` (hover) plus `activate` (click); hit testing stays outside.
- No shortcut, icon, or accelerator fields; `MenuItem` carries id, label, kind,
  enabled, checked, and children only.
- The accessibility projection maps every entry (including separators) to
  `RoleMenuItem`, as the 0.0.1 contract requires; a richer separator/menu role
  split needs more roles in `gui_accessibility_tree`.
- No type-ahead, scrolling for long menus, or dynamic item sources.
- Accessibility is a projection only: no announcements and no live-region
  updates.
