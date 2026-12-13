# gui_widget_core

Widget identity, typed properties, semantic roles, state flags, composition
contracts, and the adapters to the GUI foundations for the Noctivue GUI feature
libraries. It is deliberately **renderer-free**: no drawing, window handles, or
native widgets live here.

Version `0.0.2` adds adapters to `gui_reactive_state`, `gui_event_routing`,
`gui_layout_constraints`, and `gui_theme_engine`. The public surface is
pre-stability.

## Public surface

One `lib/main.nv` re-exports nine namespaces:

| Namespace | What it provides |
| --- | --- |
| `identity` | `WidgetId` as a root-to-node path: `root_id`, `child_id`, `id_parent`, `id_slot`, `id_eq`, `id_precedes`, `id_has_prefix`, `id_is_descendant`, `id_key`, `parse_key`, `validate`, `max_depth` |
| `properties` | `PropertyKey`, `PropertyValue`, `Property`, and a deterministic bag: `set_property`, `remove_property`, `find_property`, `merge_properties`, typed accessors |
| `semantics` | `SemanticRole` and its traits: `role_name`, `role_is_interactive`, `role_is_value_bearing`, `role_is_container`, `role_from_name` |
| `state` | `WidgetFlags` plus total transitions: `focus`, `blur`, `hover`, `press`, `release`, `activate`, `set_checked`, `toggle_checked`, `set_expanded`, `set_selected`, `describe` |
| `composition` | Flat `WidgetArena` of `WidgetRecord`s: `insert`, `insert_root`, `children`, `descendants`, `preorder`, `remove_subtree`, `set_property`, `set_flags`, `validate` |
| `observers` | Property <-> observable bridge: `property_state`, `observable_for`, `sync_observable`, `write_back`, `write_back_custom`, `subscribe_log`, `unsubscribe` |
| `events` | Routed event -> flag transitions: `apply`, `pointer_flags`, `keyboard_flags`, `lifecycle_flags` |
| `constraints` | Property-driven geometry: `constraints_from_properties`, `limit_size`, `content_rect`, `distribute`, `add` |
| `styles` | `StyleToken` resolution: `style_token`, `resolve_style`, `resolve_style_color`, `resolve_style_length`, `resolve_property_color`, `themed`, `themed_dark` |

## Minimal example

```noctivue
import composition
import identity
import semantics
import state

main():
    var arena = composition::empty_arena()
    match composition::insert_root(arena, semantics::Generic, [], state::default_flags()):
        Ok(next): arena = next
        Err(e): panic("expected root: {e}")
    println("{composition::record_count(arena)}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

## Tests

    noct test

## Direct dependencies (0.0.2)

Registry packages, pinned exactly: `gui_reactive_state =0.0.1`,
`gui_event_routing =0.0.1`, `gui_layout_constraints =0.0.1`,
`gui_theme_engine =0.0.1`.

`gui_accessibility_tree` is deliberately **not** a dependency: it depends on
this package, so importing it would create a package cycle. The accessibility
projection lives there.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  negative or over-depth ids, duplicate slots, unknown parents, updates to
  unknown widgets, impossible focus/press requests, missing or non-scalar
  properties, and unknown theme tokens are errors, never silent no-ops.
- `composition::validate` reports *all* structural and state problems instead of
  stopping at the first.
- Identity is deterministic: the same tree built twice yields the same ids.
  There is no counter and no hidden registry.

## Compatibility notes for 0.0.2

- `PropertyValue` variants were renamed to unique names: `TextValue`,
  `FlagValue`, `NumberValue`, `IdentityValue`. The old names collided with
  `StateValue` variants from `gui_reactive_state` in the flat import namespace.
- The package now requires the four foundation dependencies above.

## Limitations (0.0.2)

- No renderer, event loop, or native adapter. The adapters are pure value
  transformations.
- No accessibility bridge (see the cycle note above).
- The arena is flat and validated by scan; it is not optimized for very large
  trees.

## Roadmap

See `docs/0.0.2-dependencies.md` and `docs/overview.md`. `libs/ui` is updated
last, after all feature packages have published versions.
