# gui_dialogs

Dialog state, modal focus scope, actions and results, dismissal rules, and
accessible announcement metadata for the Noctivue GUI feature libraries. It is
deliberately **renderer-free**: no drawing, window handles, native dialogs, or
platform input live here. An adapter reads `DialogState` and draws; this package
decides what a dialog *is* and how it changes.

Version `0.0.1` is pre-stability. The package is built against
`gui_widget_core` `0.0.2`, `gui_window_management` `0.0.1`,
`gui_event_routing` `0.0.1`, `gui_focus_management` `0.0.2`,
`gui_accessibility_tree` `0.0.2`, and `gui_theme_engine` `0.0.1`.

## Public surface

`lib/main.nv` re-exports ten namespaces:

| Namespace | What it provides |
| --- | --- |
| `kind` | `DialogKind` (`Info`, `Warning`, `Error`, `Confirm`, `Custom`), `kind_name`, `kind_from_name`, `from_name` |
| `action` | `DialogAction`, `action_kinds`, `is_action_kind`, `action_kind_name`, `dialog_action`, `validate_action`, `primary_action`, `secondary_action`, `destructive_action`, `action_eq`, `describe_action` |
| `state` | `DialogState`, `dialog`, `is_open`, `is_dismissible`, `action_count`, `action_at`, `find_action_index`, `find_action`, `has_action`, `with_action`, `with_dismissible`, `open_dialog`, `close_dialog`, `validate_state`, `focus_next`, `focus_previous`, `focused_action_id`, `focused_action`, `set_action_enabled` |
| `outcome` | `DialogResult` (`Accepted(String)`, `Dismissed`), `DialogOutcome`, `result_name`, `accepted_action_id`, `is_accepted`, `is_dismissed`, `activate`, `dismiss` |
| `input` | `handle_key` |
| `a11y` | `to_accessible_node`, `to_accessible_tree`, `announcement` |
| `modal` | `dialog_scope`, `enter_dialog_scope` |
| `window` | `dialog_window_title`, `dialog_window_config` |
| `style` | `kind_color_token`, `kind_color`, `style_tokens` |
| `describe` | `describe` |

## Minimal example

```noctivue
import kind
import action
import state
import outcome

fn expect_dialog(result: Result<state::DialogState, String>) -> state::DialogState:
    match result:
        Ok(value): value
        Err(e): panic("expected dialog: {e}")

fn expect_action(result: Result<action::DialogAction, String>) -> action::DialogAction:
    match result:
        Ok(value): value
        Err(e): panic("expected action: {e}")

main():
    let prompt = expect_dialog(state::dialog(kind::Confirm, "Save?", "Keep changes?"))
    let save = expect_action(action::primary_action("save", "Save"))
    let ready = expect_dialog(state::with_action(prompt, save))
    let opened = expect_dialog(state::open_dialog(ready))
    match outcome::activate(opened):
        Ok(result):
            println("{outcome::result_name(result.result)}")
        Err(e):
            panic("activate: {e}")
```

`examples/minimal.nv` is a complete, compiling example that builds a confirm
dialog, moves focus with Tab, disables an action, accepts the dialog, projects
it to accessibility, focus scope, and window metadata, and dismisses a second
dialog:

    noct run examples/minimal.nv

Expected output:

```text
announce: Dialog Save changes?: Your edits will be lost.
tab focus: discard
after disable, tab focus: save
state: dialog[confirm] open dismissible focus=save actions=[save(primary,enabled), discard(destructive,disabled), cancel(secondary,enabled)] "Save changes?": Your edits will be lost.
scope: modal
window: Save changes?
/ dialog name="Save changes?" value="Your edits will be lost." states=[enabled,visible,focusable,focused]
  /0 button name="Save" value="primary" states=[enabled,visible,focusable,focused]
  /1 button name="Discard" value="destructive" states=[disabled,visible]
  /2 button name="Cancel" value="secondary" states=[enabled,visible,focusable]
activate: accepted:save
dialog closed
dismiss: dismissed
```

## Tests

    noct test

Eleven contract files cover kind names, action validation, state edits and the
focus invariant, action focus skipping and wrapping, outcomes, key handling,
accessible projection and announcements, modal scope entry, window metadata,
theme tokens, and exact descriptions.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` - `identity::WidgetId` for accessible node ids.
- `gui_window_management =0.0.1` - `config::WindowConfig` and
  `size::LogicalSize` for host-window metadata.
- `gui_event_routing =0.0.1` - normalized `Event` / `KeyEvent` handled by
  `input`.
- `gui_focus_management =0.0.2` - `scope::FocusScope` / `ScopeStack` for the
  modal focus-scope bridge.
- `gui_accessibility_tree =0.0.2` - `node::AccessibleNode`,
  `role::AccessibleRole`, and `tree::AccessibilityTree` for the read-only
  projection.
- `gui_theme_engine =0.0.1` - `theme::Theme` and `tokens::TokenSet` for the
  style bridge.

No `path:` or `git:` dependencies are used. `nestpkg.lock` records the full
transitive closure (eight packages), so a fresh store can resolve every module
the suite imports.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared. Inputs are never mutated.
- Constructors validate: an unknown kind name, an empty action id or label, a
  non-canonical action kind, an empty dialog title or message, and malformed
  window sizes are rejected with a specific message.
- Edits fail closed: duplicate action ids, a focused index that is out of range
  or points at a disabled action, opening an open dialog, closing a closed one,
  accepting a closed dialog, dismissing a non-dismissible one, activating with
  no focused action, and focusing with no actions or no enabled actions are all
  errors, never silent no-ops.
- `with_action` re-validates a hand-built action and focuses the first enabled
  action when nothing is focused. `set_action_enabled` keeps the invariant:
  disabling the focused action hands focus to the next enabled action (wrapping)
  or clears it; enabling while nothing is focused focuses the action.
- `focus_next` / `focus_previous` visit only enabled actions and wrap at both
  ends. From "nothing focused", forward starts at the first enabled action and
  backward at the last.
- `activate` returns `Accepted(id)` with the dialog already closed; `dismiss`
  returns `Dismissed` with the dialog already closed. The outcome carries the
  new state so callers never read a stale value.
- `handle_key` handles only key-down Escape, Tab, Shift+Tab, and Enter. Other
  events, key-up, key-repeat, and unrelated keys return the state unchanged. A
  refused key is an error: Escape on a fixed dialog, Tab with no enabled action,
  Enter with no focused action, and any dialog key on a closed dialog.

## Limitations (0.0.1)

- No renderer, event loop, native window, or platform dialog. An adapter must
  draw the state, feed normalized events into `handle_key`, and apply the
  returned state.
- No pointer interaction, default-button marking, action shortcuts, or
  multi-dialog stack in the model. `modal` exposes the current dialog's scope;
  blocking other widgets and restoring focus afterwards remain the caller's job.
- Accessibility is a deterministic projection: no live-region mutation, no
  announcement delivery, and the message is carried in the node's `value`
  because the accessible-node model has no separate description slot.
- Window integration is metadata only: it derives a title and a fixed decorated
  `WindowConfig`; it never opens a window.
- Style tokens and `describe` text are package-specific, versionless formats:
  stable for a given build, not promised wire formats.
- **Flat-namespace caveat:** Noctivue merges every linked module's exports into
  one namespace per compilation. Shared variant names (for example
  `DialogKind::Custom` and widget-core's `PropertyKey::Custom`, or
  `PointerAction::Pressed` and theme `InteractionState::Pressed`) resolve to one
  of them depending on link order. Import `gui_dialogs` before packages that
  link widget-core composition, or obtain the custom kind with
  `kind_from_name("custom")`. This is a language-level limitation, not a change
  to this package's API.
