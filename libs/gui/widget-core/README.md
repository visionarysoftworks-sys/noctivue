# gui_widget_core

Widget identity, typed properties, semantic roles, state flags, and composition
contracts for the Noctivue GUI feature libraries. It is deliberately
**renderer-free**: no drawing, window handles, or native widgets live here.

Version `0.0.1` is the foundation. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports five namespaces:

| Namespace | What it provides |
| --- | --- |
| `identity` | `WidgetId` as a root-to-node path: `root_id`, `child_id`, `id_parent`, `id_slot`, `id_eq`, `id_precedes`, `id_has_prefix`, `id_is_descendant`, `id_key`, `parse_key`, `validate`, `max_depth` |
| `properties` | `PropertyKey`, `PropertyValue`, `Property`, and a deterministic bag: `set_property`, `remove_property`, `find_property`, `merge_properties`, typed accessors |
| `semantics` | `SemanticRole` and its traits: `role_name`, `role_is_interactive`, `role_is_value_bearing`, `role_is_container`, `role_from_name` |
| `state` | `WidgetFlags` plus total transitions: `focus`, `blur`, `hover`, `press`, `release`, `activate`, `set_checked`, `toggle_checked`, `set_expanded`, `set_selected`, `describe` |
| `composition` | Flat `WidgetArena` of `WidgetRecord`s: `insert`, `insert_root`, `children`, `descendants`, `preorder`, `remove_subtree`, `set_property`, `set_flags`, `validate` |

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

## Direct dependencies

None. The package uses only core language features, so it can be published and
consumed without any other registry package.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  negative or over-depth ids, duplicate slots, unknown parents, updates to
  unknown widgets, and impossible focus/press requests are errors, never silent
  no-ops.
- `composition::validate` reports *all* structural and state problems instead of
  stopping at the first.
- Identity is deterministic: the same tree built twice yields the same ids.
  There is no counter and no hidden registry.

## Limitations (0.0.1)

- No renderer, event loop, layout, or theme integration.
- No accessibility bridge: mapping `SemanticRole` to the native GUI library's
  `AccessibilityRole` lives in `gui-accessibility-tree`. Putting it here would
  force every consumer of `widget-core` to link the native GUI library, and the
  flat import namespace lets same-named enum variants collide.
- No reactivity: property changes are values, not notifications.
- The arena is flat and validated by scan; it is not optimized for very large
  trees.

## Roadmap to 0.0.2

See `docs/0.0.2-dependencies.md`. In short: `accessibility-tree`,
`reactive-state`, `event-routing`, `layout-constraints`, and `theme-engine` must
exist as published packages before `widget-core` can grow adapters to them.
`libs/ui` is updated last.
