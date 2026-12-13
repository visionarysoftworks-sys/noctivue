# gui_accessibility_tree

Accessible roles, names, values, states, parent/child relationships, and
deterministic tree snapshots for the Noctivue GUI feature libraries.

The package is **renderer-free**: no drawing, window handles, or native widgets
live here. It owns the bridge between widget-core's `SemanticRole` and the
native GUI library's `AccessibilityRole`, plus a neutral pivot role that keeps
the two bridges independent.

Version `0.0.1` is the foundation. The public surface is pre-stability.

## Public surface

`lib/main.nv` re-exports five namespaces:

| Namespace | What it provides |
| --- | --- |
| `role` | `AccessibleRole` (a neutral pivot with prefixed variants), `all_roles`, `role_name`, `role_from_name`, `role_is_interactive`, `role_is_container` |
| `node` | `AccessibleStates`, `AccessibleNode`, `default_states`, `interactive_states`, `states_equal`, `states_describe`, `node`, `simple_node`, `id_of`, `accessible_name`, `has_explicit_name`, `has_descriptive_name` |
| `tree` | Flat `AccessibilityTree` keyed by widget identity: `empty_tree`, `node_count`, `find_index`, `contains`, `find`, `root`, `insert`, `children`, `descendants`, `preorder`, `parent_of`, `remove_subtree`, `update`, `validate`, `count_role` |
| `snapshot` | `snapshot`, `snapshot_lines`, `node_line` |
| `native_bridge` | `to_native`, `from_native`, `native_role_name` |

The widget-core bridge is a separate import:

```noctivue
import gui_accessibility_tree::bridge
```

`bridge` provides `from_semantic`, `to_semantic`, `states_from_flags`, and
`project_node`. It is not re-exported by `main` because of the flat-namespace
limitation described below.

## Minimal example

```noctivue
import gui_widget_core::identity as identity
import native_bridge
import node
import role
import snapshot
import tree

main():
    var source = tree::empty_tree()
    let root_id = identity::root_id()
    source = tree::insert(source, node::node(root_id, role::RoleGeneric, "Demo", "", node::default_states()))
    # ... insert children with identity::child_id(root_id, slot) ...
    println(snapshot::snapshot(source))
    println(native_bridge::native_role_name(role::RoleButton))
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

It prints:

```text
/ generic name="Demo" value="" states=[enabled,visible]
  /0 button name="Refresh" value="" states=[enabled,visible,focusable]
    /0/0 static-text name="Status" value="Ready" states=[enabled,visible]
nodes: 3
button native role: PushButton
```

## Tests

The dependency is resolved from an isolated store so tests never touch a
developer cache:

```powershell
$env:NOCT_STORE="$env:TEMP\noct-store-a11y"
$env:NOCT_KEYS="$env:TEMP\noct-keys-a11y"
noct add gui_widget_core --index https://raw.githubusercontent.com/noctivue-language/registry/main
noct test
```

`--index` also accepts a local clone of the signed registry repository when it
is served through the signed-catalog adapter; the flat file-index layout is a
different format. `nestpkg.lock` pins `gui_widget_core` 0.0.1 and its content
hash.

## Direct dependencies

- `gui_widget_core =0.0.1` (registry) for `identity::WidgetId`,
  `semantics::SemanticRole`, and `state::WidgetFlags`.
- The native GUI library (`gui::widget`) is the SDK standard library, not a
  package dependency, so it is not listed in `nestpkg.nvpm`.

## Role mapping

`AccessibleRole` names match widget-core exactly (`role_name` is the same
kebab-case string), and the native bridge maps them to `AccessibilityRole`:

| Neutral | widget-core | Native |
| --- | --- | --- |
| `RoleGeneric` | `Generic` | `GenericControl` |
| `RoleButton` | `Button` | `PushButton` |
| `RoleLink` | `Link` | `Link` |
| `RoleCheckBox` | `CheckBox` | `CheckBoxRole` |
| `RoleRadioButton` | `RadioButton` | `RadioButtonRole` |
| `RoleSwitch` | `Switch` | `SwitchRole` |
| `RoleSlider` | `Slider` | `SliderRole` |
| `RoleComboBox` | `ComboBox` | `ComboBox` |
| `RoleTextInput` | `TextInput` | `EditableText` |
| `RoleStaticText` | `StaticText` | `StaticText` |
| `RoleHeading` | `Heading` | `HeadingRole` |
| `RoleList` | `List` | `ListRole` |
| `RoleListItem` | `ListItem` | `ListItemRole` |
| `RoleTable` | `Table` | `Table` |
| `RoleColumnHeader` | `ColumnHeader` | `ColumnHeader` |
| `RoleTab` | `Tab` | `TabRole` |
| `RoleMenuItem` | `MenuItem` | `MenuItemRole` |
| `RoleDialog` | `Dialog` | `DialogRole` |
| `RoleAlert` | `Alert` | `AlertRole` |
| `RoleProgress` | `Progress` | `ProgressIndicator` |
| `RoleImage` | `Image` | `ImageRole` |

## Limitations (0.0.1)

- **Two bridges, one at a time.** Noctivue's flat import namespace merges enum
  variants by name. widget-core's `SemanticRole` and the native
  `AccessibilityRole` share `StaticText`, `Link`, `ComboBox`, `Table`, and
  `ColumnHeader`, so a program that links `bridge` and `native_bridge` together
  is ambiguous. `main` exposes the native bridge; import `bridge` instead when
  the source is widget-core. The neutral `role` module is the pivot.
- No renderer, event loop, layout, or platform accessibility service. The tree
  is data an adapter can consume; it does not announce anything.
- No live regions, relationships (`labelled_by`, `described_by`), or
  announcements yet.
- Snapshots are a stable human/diff format, not a parser input.
- The tree is flat and validated by scan; it is not optimized for very large
  trees.
- No automatic projection from a widget-core `WidgetArena`; `bridge::project_node`
  projects one record at a time and `tree::insert` places it.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  duplicate ids, unknown parents (orphans), a second root, over-depth ids,
  updates to unknown nodes, and removing twice are errors, never silent no-ops.
- `tree::validate` reports *all* structural problems (invalid ids, duplicates,
  multiple roots, missing parents) instead of stopping at the first.
- `node::accessible_name` is never empty: explicit name, then value, then role
  name.
- Ordering is deterministic: traversal sorts by widget id path (pre-order), so
  snapshots do not depend on insertion order.

## Roadmap to 0.0.2

- Project a widget-core `WidgetArena` into an `AccessibilityTree` directly
  (`composition` records to nodes), once the bridge split can be revisited.
- Parse snapshots back into trees for golden-test tooling.
- Add relationships, live regions, and announcement metadata.
- Native adapter acceptance: screen-reader exposure, focus events, and
  platform accessibility providers are experimental until an adapter
  implements and accepts them.
- Keep `libs/ui` as the one-import facade; it should re-export this package under
  a distinct `gui_accessibility_tree` alias so feature namespaces do not
  collide.
