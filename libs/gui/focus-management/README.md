# gui_focus_management

Deterministic focus rings, focus scopes, focus transfer validation, and
keyboard traversal over **semantic widget identity** for the Noctivue GUI
feature libraries. It is deliberately **renderer-free**: no drawing, window
handles, native focus handles, or platform input live here.

Version `0.0.1` is pre-stability. The package is built against
`gui_widget_core` `0.0.2` and `gui_event_routing` `0.0.1`.

## Public surface

One `lib/main.nv` re-exports six namespaces:

| Namespace | What it provides |
| --- | --- |
| `order` | Deterministic candidate order: `arena_order` (arena pre-order), `explicit_order` (validated, duplicate-free), `order_index`, `order_contains`, `order_key`, `parse_order_key` |
| `transfer` | `FocusRejection` (`Unknown`, `Disabled`, `Hidden`, `NotFocusable`), `focus_eligibility`, `can_focus`, `FocusTransfer`, `transfer`, `focus_widget`, `apply_transfer`, `blur_all`, `rejection_name`, `rejection_message` |
| `ring` | `FocusRing` plus `empty_ring`, `ring_from_arena`, `ring_from_ids`, `ring_current`, `ring_next`, `ring_previous`, `ring_focus`, `ring_clear`, `ring_eq`, `ring_order`, `ring_index`, `ring_count`, `ring_is_empty` |
| `scope` | `FocusScope`, `ScopeStack`, `empty_scope_stack`, `focus_scope`, `root_scope`, `modal_scope`, `enter_scope`, `enter_scope_in`, `exit_scope`, `active_scope`, `scope_entries`, `scope_contains`, `scope_isolates`, `scope_depth`, `scope_stack_depth`, `scope_is_modal`, `ring_in_scope` |
| `traversal` | `TraversalDirection` (`Forward`, `Backward`), `traversal_direction`, `is_traversal_event`, `traverse`, `direction_name` |
| `serialize` | Stable keys: `ring_key`, `parse_ring_key`, `scope_stack_key`, `parse_scope_stack_key` |

## Minimal example

```noctivue
import gui_widget_core::identity
import ring
import serialize

main():
    let ids = [identity::root_id()]
    match ring::ring_from_ids(ids):
        Ok(focus):
            let key = serialize::ring_key(focus)
            println("{key}")
        Err(e):
            panic("expected a ring: {e}")
```

`examples/minimal.nv` is a complete, compiling example that builds a small
arena, walks it with Tab and Shift+Tab, enters a scope, and prints stable keys:

    noct run examples/minimal.nv

Expected output:

```text
tab x4: /,/0,/1,/1/0,*/1/1
shift+tab: /,/0,/1,*/1/0,/1/1
scoped ring: /1,*/1/0,/1/1
scopes: /1:0
scoped next: /1,/1/0,*/1/1
```

The `*` marks the current entry; unmarked entries are the candidate order.

## Tests

    noct test

Six contract files cover order, ring movement and wrap, scope isolation,
transfer rejection, event mapping, and serialization.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` - `identity::WidgetId`, `composition::WidgetArena`,
  `state::WidgetFlags`.
- `gui_event_routing =0.0.1` - normalized `Event` / `KeyEvent` and its
  payload accessors.

No `path:` or `git:` dependencies are used. `nestpkg.lock` records the two
direct packages. Only the `gui_widget_core` modules this package imports
(`identity`, `state`, `composition`, `semantics`) are compiled, so widget-core's
other transitive packages are not needed in this closure; a fresh store resolves
and runs the suite from the two locked packages alone.

`gui_accessibility_tree` is deliberately **not** a dependency: its `0.0.1`
release pins `gui_widget_core` `0.0.1`, which conflicts with the `0.0.2` pin
this package needs in one dependency closure. Accessibility integration
(announcing focus changes, exposing the active scope) waits for
`gui_accessibility_tree` `0.0.2`.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared. The input arena, ring, and scope stack are never
  mutated.
- Fallible operations return `Result<T, String>` or
  `Result<T, FocusRejection>` with a specific message: unknown widgets,
  disabled/hidden/non-focusable targets, out-of-ring targets, duplicate ids,
  empty rings, exiting an empty scope stack, non-nested scopes, and malformed
  serialized keys are errors, never silent no-ops.
- `transfer::focus_widget` validates the target **before** changing anything,
  then blurs every other focused widget and focuses the target, so at most one
  widget is focused. A rejected transfer leaves the caller's arena untouched.
- `ring_next` / `ring_previous` skip widgets that are missing, disabled, hidden,
  or not focusable, and wrap at both ends. From "nothing focused", forward
  starts at the first eligible entry and backward at the last.
- A focus scope is a widget subtree rooted at a `WidgetId`. The innermost scope
  on the stack isolates traversal; scopes must nest inside the active scope.
  Filtering a ring is non-destructive, so leaving a scope restores the original
  ring.

## Limitations (0.0.1)

- No renderer, event loop, native focus handle, or platform adapter. An adapter
  must feed normalized events into `traversal::traverse` and apply
  `transfer::focus_widget` to its arena.
- No pointer-based focus, hit testing, or focus-follows-mouse.
- Scopes only isolate traversal. Modality policy (Escape dismissal, pointer
  blocking, focus restoration policy) belongs to the caller; `modal` is a flag,
  not an enforced behavior.
- Focus order is arena pre-order or an explicit list. There is no `tabindex`
  style property, weight, or grouping yet.
- No accessibility announcements or accessible-name computation.
- Serialized key formats are package-specific, versionless, and pre-stability:
  they are stable for a given build, not a promised wire format.

## Compatibility notes for widget-core 0.0.2

- The package uses only foundation types from `gui_widget_core` `0.0.2`:
  `identity::WidgetId`, `composition::WidgetArena`, and `state::WidgetFlags`.
  It does not use widget-core's event adapter; traversal consumes
  `gui_event_routing` events directly.
- `gui_event_routing` is pinned to `0.0.1`, the same version widget-core `0.0.2`
  itself depends on, so one closure has a single event-routing version.
- The dependency on `gui_accessibility_tree` is deferred as described above;
  adding `0.0.1` would put two widget-core versions in one closure.
