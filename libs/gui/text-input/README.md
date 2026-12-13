# gui_text_input

Single-line editable text value for the Noctivue GUI feature libraries. It
models the state an editable widget needs: the value, caret and selection,
focus and enabled flags, a placeholder, a validation message, clipboard
actions, and an IME composition contract. It is deliberately **renderer-free
and platform-free**: no drawing, no native text fields, no clipboard or IME
calls, and no widget tree live here. A native adapter decodes platform input
into `gui_event_routing` events and applies the pure transitions in this
package.

Version `0.0.1` is the first contract and is pre-stability.

## Public surface

One `lib/main.nv` re-exports eight namespaces:

| Namespace | What it provides |
| --- | --- |
| `text_state` | `TextInputState`; `empty_input`, `input_state`, `rebuild` (internal), `normalized`, `validate_state`, `set_value`, `set_placeholder`, `focus`, `blur`, `set_enabled`, `is_focused`, `is_enabled`, `value_length`, `has_selection`, `placeholder_shown`, `describe`. |
| `selection` | `CaretMove`; `caret_move_name`, `move_caret`, `extend_caret`, `select_all`, `selection_range` (a `gui_input_methods::range::TextRange`), `selection_text`, `delete_selection`, `insert_text`, `backspace`, `delete_forward`. |
| `clipboard` | `copy`, `cut`, `cut_state`, `paste` over plain strings; `paste` collapses line breaks to spaces. |
| `validation` | `set_validation`, `validate_non_empty`, `max_length`, `is_valid`, `validation_message`. |
| `ime` | `set_composition`, `commit_composition`, `cancel_composition`, `composition_preview`, `composition_preedit`, `composition_caret`, `composition_has_selection`, `composition_length` over `gui_input_methods::composition`. |
| `input` | `key_event` reducing a `gui_event_routing::event::Event` into the next state. |
| `access` | `to_accessible_node` producing a `gui_accessibility_tree::node::AccessibleNode` with role `RoleTextInput`. |
| `style` | `to_font_request` producing a validated `gui_typography::font::FontRequest`. |

## Minimal example

```noctivue
import text_state
import input
import gui_event_routing::event

fn main():
    var field = text_state::input_state("Hello")
    match event::key_down("ArrowLeft", event::no_modifiers()):
        Ok(moved):
            match input::key_event(field, moved):
                Ok(next): println(text_state::describe(next))
                Err(e): println(e)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, running example; it seeds a value, edits
with key events, selects and copies, pastes a multi-line string, validates,
composes and commits an IME preedit, and projects accessibility and typography:

    noct run examples/minimal.nv

Output:

```text
start: value("Hello") caret=5 selection=5..5 placeholder("Search")
caret after two lefts: 3
copied: Hello
typed over selection: x
pasted single line: xabc def
validation: value exceeds maximum length of 5
preedit: にほ
preview: aにほc
committed: a日本c
a11y role: text-input
a11y name: Search
font: system-ui upright normal 14
```

## Tests

    noct test

Nine files cover the state invariants and transitions (`state_test`), caret and
editing (`selection_test`), clipboard actions (`clipboard_test`), validation
(`validation_test`), IME composition (`ime_test`), key reduction (`input_test`),
accessibility (`access_test`), typography (`style_test`), and the package entry
point (`entry_test`). The suite runs `9 passed, 0 failed, 0 skipped`.

## Direct dependencies

- `gui_widget_core: =0.0.2` (tier native) - `identity::WidgetId` for accessible
  node identity.
- `gui_event_routing: =0.0.1` (tier native) - normalized `Event`, `KeyEvent`,
  and text payloads consumed by `input`.
- `gui_focus_management: =0.0.2` (tier native) - `traversal::is_traversal_event`
  so Tab/Shift+Tab stay owned by focus traversal.
- `gui_input_methods: =0.0.2` (tier native) - character-indexed `text` helpers,
  validated `range::TextRange`, and the `composition` session used by `ime`.
- `gui_accessibility_tree: =0.0.2` (tier native) - `node::AccessibleNode` and
  `role::AccessibleRole` for the accessibility projection.
- `gui_typography: =0.0.1` (tier native) - `font::FontRequest` validation and
  style helpers for the typography projection.

All are registry dependencies pinned with `=`. There are no `path:` or `git:`
dependencies in the manifest, and the lock records the full transitive closure.

## Model and rules

- **Offsets count characters.** Caret and selection offsets are runtime `Char`
  indices, the same unit as `string[index]`, not bytes or grapheme clusters.
- **The selection is half-open.** `selection_start..selection_end` covers
  `[start, end)`. A collapsed selection means no selection is active.
- **Invariants are explicit.** A well-formed state has ordered offsets inside
  the value, a caret inside the value, the caret at the offset of a collapsed
  selection, and the caret on one edge of an active selection.
  `validate_state` re-checks a hand-built state without repairing it;
  `normalized` clamps one before an edit, so no operation panics.
- **Editing replaces the selection.** `insert_text`, `backspace`, and
  `delete_forward` delete the active selection first, then edit at the caret.
  The caret collapses after every edit.
- **Shift extends, plain movement collapses.** `extend_caret` keeps the far
  edge anchored; `move_caret` collapses an active selection onto its
  start/end edge before moving.
- **Focus is gated by enabled.** `focus` rejects a disabled input, and
  `set_enabled(false)` clears focus. Disabling never edits the value.
- **Validation is a message.** `""` means valid; `validate_non_empty` and
  `max_length` set or clear it deterministically and never truncate the value.
- **Composition is anchored and stale-safe.** A session starts at the caret
  (a selection must be collapsed), the preedit is only an overlay for
  `composition_preview`, and `commit_composition` rejects a session whose text
  no longer matches the input value. Cancel drops the preedit only.
- **Keys are reduced, not dispatched.** `key_event` handles arrows/Home/End
  (Shift extends), Backspace/Delete, printable keys (including `Space`), and
  Ctrl/Cmd+A; Enter is ignored for a single-line input, Tab/Shift+Tab are left
  to focus traversal, and key-up never edits.
- **Accessibility is a projection.** The node carries role `RoleTextInput`,
  the caller's label, the value, and enabled/focusable/focused/selected states.
- **Typography is a request.** The theme is a resolved base `FontRequest`; it is
  validated and, while the placeholder is displayed, slanted italic. No font is
  loaded or shaped.

## Ownership and error behavior

- States, ranges, sessions, and nodes are plain immutable values: every
  operation takes its input and returns the next value, with no global or
  shared mutable state. Strings are managed by the runtime.
- Fallible operations return `Result<T, String>` with a specific message:
  focusing a disabled input, a caret or selection outside the value, a
  non-collapsed composition anchor, a stale composition session, empty
  committed text, invalid theme requests, a disabled input receiving keys, and
  non-keyboard events are errors, never silent no-ops. Clamping is opt-in via
  `normalized` (and `set_value`), never hidden inside validation.

## Limitations (0.0.1)

- No renderer, native text field, clipboard, or IME adapter. A platform adapter
  must feed normalized events and apply the returned state.
- Offsets are character-indexed, not grapheme-cluster aware; a combining
  sequence or an emoji ZWJ sequence is several offsets.
- `copy` and `cut` return clipboard payloads only; `cut_state` removes the
  selection. There is no clipboard permission or failure model in this
  package.
- Composition supports one preedit range and one selection; there is no clause
  or segmentation model. Composing over a selection is rejected rather than
  replacing it.
- `to_font_request` makes one state-dependent choice (italic placeholder); all
  other typography comes from the caller's theme request.
- Password masking, undo/redo, horizontal scrolling, and word-wise caret
  movement are future packages or callers, not part of this contract.
