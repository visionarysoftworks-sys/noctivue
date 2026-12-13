# gui_text_area

Multi-line editable text for the Noctivue GUI feature libraries. It models the
state a text-area widget needs: a value with `\n` line breaks, caret and
selection, a line/column scroll origin, focus and enabled flags, a placeholder,
and a line limit. Line navigation, multi-line editing, clipboard actions,
scrolling, keyboard reduction, IME composition, and an accessibility projection
are layered on top of `gui_text_input` and `gui_layout_constraints`.

It is deliberately **renderer-free and platform-free**: no drawing, no native
text view, no clipboard or IME calls, and no widget tree live here. A native
adapter decodes platform input into `gui_event_routing` events and applies the
pure transitions in this package.

Version `0.0.1` is the first contract and is pre-stability.

## Public surface

One `lib/main.nv` re-exports nine namespaces:

| Namespace | What it provides |
| --- | --- |
| `area_state` | `TextAreaState`; `empty_area`, `area_state`, `area_rebuild` (internal), `area_with_scroll` (internal), `area_with_fields` (internal), `normalized`, `validate`, `set_area_value`, `set_area_placeholder`, `set_area_max_lines`, `focus_area`, `blur_area`, `set_area_enabled`, `is_focused`, `is_enabled`, `value_length`, `has_selection`, `placeholder_shown`, `current_line`, `current_column`, `describe`. |
| `lines` | `line_count`, `line_index_of`, `line_start`, `line_end`, `line_length`, `line_text`, `max_line_length`, `line_offset`. |
| `navigation` | `CaretMove`; `caret_move_name`, `move_caret`, `extend_caret`, `select_all`, `selection_text`. |
| `editing` | `insert_text`, `newline`, `backspace`, `delete_forward`, `delete_selection`, `require_max_lines`. |
| `clipboard` | `copy`, `cut`, `cut_state`, `normalize_line_endings`, `paste` over plain strings; `paste` keeps line breaks. |
| `scrolling` | `visible_lines`, `visible_columns`, `scroll_to_caret` over a pixel viewport. |
| `ime` | `set_composition`, `commit_composition`, `cancel_composition`, `preedit_preview`, `preedit_text`, `preedit_caret`, `preedit_has_selection`, `preedit_length` over `gui_input_methods::composition`. |
| `input` | `key_event`, `key_event_with_page`, `default_page_lines` reducing a `gui_event_routing::event::Event` into the next state. |
| `access` | `to_accessible_node` producing a `gui_accessibility_tree::node::AccessibleNode` with role `RoleTextInput`. |

## Minimal example

```noctivue
import area_state
import input
import gui_event_routing::event

fn main():
    match area_state::area_state("first\nsecond"):
        Ok(note):
            match event::key_down("Enter", event::no_modifiers()):
                Ok(pressed):
                    match input::key_event(note, pressed):
                        Ok(next): println(area_state::describe(next))
                        Err(e): println(e)
                Err(e): println(e)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, running example; it seeds a multi-line
value, edits with key events, navigates lines, pastes CRLF text, scrolls the
caret into view, copies a selection, composes and commits an IME preedit,
projects accessibility, and shows a rejected insert over the line limit:

    noct run examples/minimal.nv

Output:

```text
start: value("first line\nsecond line") caret=22 selection=22..22 scroll=0:0 lines=2 max_lines=unlimited
after enter: value("first line\n\nsecond line") caret=12 selection=12..12 scroll=0:0 lines=3 max_lines=unlimited
down: line 2 column 0
lines after paste: 4
scroll: 0:0
copied lines: 4
preview starts: にほfirst line

alpha
betasecond line
committed length: 35
preedit: にほ
a11y: Notes RoleTextInput
limit: text would exceed the maximum of 2 lines
```

## Tests

    noct test

Ten files cover the state invariants and description (`state_test`), the line
model (`lines_test`), caret and selection movement across lines
(`navigation_test`), multi-line editing and line limits (`editing_test`),
clipboard actions (`clipboard_test`), the scrolling model (`scrolling_test`),
IME composition (`ime_test`), key reduction (`input_test`), accessibility
(`access_test`), and the package entry point (`entry_test`). The suite runs
`10 passed, 0 failed, 0 skipped`.

## Direct dependencies

- `gui_text_input: =0.0.1` (tier native) - the single-line state invariants,
  `TextInputState`, and the IME composition contract this package adapts to a
  multi-line value.
- `gui_layout_constraints: =0.0.1` (tier native) - overflow-safe
  `arithmetic::checked_add` and `arithmetic::clamp` for viewport scrolling.

Both are registry dependencies pinned with `=`. There are no `path:` or `git:`
dependencies in the manifest, and the lock records the full transitive closure.
The shared contract modules used alongside them - `gui_event_routing::event`,
`gui_accessibility_tree::{node, role}`, `gui_widget_core::identity`, and
`gui_input_methods::composition` - arrive through that same closure, so they
need no extra manifest entry.

## Model and rules

- **Offsets count characters.** Caret, selection, line, and column offsets are
  runtime `Char` indices, the same unit as `string[index]`, not bytes or
  grapheme clusters.
- **Line breaks are `\n`.** A line is a maximal run without `\n`; the separator
  belongs to neither line. `""` is one empty line and `"a\n"` is two lines.
  Values containing `\r` are rejected by `area_state` and `validate`;
  `insert_text`, `paste`, and the IME commit path normalize `\r\n` and `\r` to
  `\n` instead.
- **The selection is half-open.** `selection_start..selection_end` covers
  `[start, end)`. A collapsed selection means no selection is active.
- **Invariants are explicit.** A well-formed state has ordered offsets inside
  the value, the caret at the offset of a collapsed selection or on one edge of
  an active one, no `\r`, a scroll origin on a real line within that line's
  length, and a non-negative line limit. `validate` re-checks a hand-built state
  without repairing it; `normalized` clamps it before an edit, so no operation
  panics.
- **Editing replaces the selection.** `insert_text`, `backspace`,
  `delete_forward`, `newline`, and `paste` delete the active selection first,
  then edit at the caret; the caret collapses after every edit.
- **`max_lines` is a growth cap.** `0` means unlimited. A positive limit
  rejects an insertion (including a paste or IME commit) that would exceed it
  with `"text would exceed the maximum of N lines"`; existing text is never
  truncated, and a rejected edit leaves the area unchanged.
- **Vertical movement keeps the preferred column.** Up/Down project the
  caret's current column onto the target line, clamped to its length.
  Home/End are line-relative; document bounds and Ctrl+Home/End are separate
  moves. PageUp/PageDown move by whole viewport lines.
- **Shift extends, plain movement collapses.** `extend_caret` keeps the far
  edge anchored; `move_caret` collapses an active selection onto its
  start/end edge for Left/Right before moving.
- **Scrolling is a separate model.** `scroll_to_caret` converts a pixel
  viewport (`viewport_width`, `viewport_height`, `line_height`, `char_width`)
  into whole line/column capacities, then moves the scroll origin only as far
  as needed to keep the caret visible. A zero-size viewport pins the origin to
  the caret. Scroll offsets are lines and characters, never pixels.
- **Keys are reduced, not dispatched.** `key_event` handles Enter
  (newline), arrows/Home/End/PageUp/PageDown (Shift extends), Backspace,
  Delete, printable keys (including `Space`), and Ctrl/Cmd+A; Ctrl/Cmd+Home/End
  jump to document bounds. Tab/Shift+Tab are left to focus traversal and key-up
  never edits. `key_event_with_page` takes an explicit page size;
  `key_event` uses `default_page_lines()` (10).
- **Composition is anchored and stale-safe.** `set_composition` adapts the
  area to `gui_text_input::ime`: it starts at the caret (a selection must be
  collapsed), the preedit is only an overlay for `preedit_preview`, and
  `commit_composition` rejects a session whose text no longer matches the area
  value. Cancel drops the preedit only.
- **Accessibility is a projection.** The node carries role `RoleTextInput`,
  the caller's label, the multi-line value, and enabled/focusable/focused/
  selected states. Line structure is carried by the value's newlines.

## `describe` format

`describe` renders one stable line, escaping `\`, `"`, `\n`, `\r`, and `\t` in
the value and placeholder:

```text
value("a\nb") caret=3 selection=1..3 scroll=0:0 lines=2 max_lines=unlimited focused placeholder("hi")
```

`lines=` is the current line count, `max_lines=unlimited` appears for `0`, and
`focused`, `disabled`, and `placeholder(...)` appear only when set.

## Ownership and error behavior

- States are plain immutable values: every operation takes its input and
  returns the next value, with no global or shared mutable state. Strings are
  managed by the runtime.
- Fallible operations return `Result<T, String>` with a specific message: a
  value containing `\r`, an out-of-range or unordered selection, a caret off a
  selection edge, an invalid scroll origin, a negative line limit, focusing a
  disabled area, a disabled area receiving keys, a non-keyboard event, an
  insertion over the line limit, a non-collapsed composition anchor, a stale
  composition session, empty committed text, an invalid viewport, and a
  non-positive line height or character width are errors, never silent no-ops.
  Clamping is opt-in via `normalized` (and the edit helpers), never hidden
  inside `validate`.

## Limitations (0.0.1)

- No renderer, native text view, clipboard, or IME adapter. A platform adapter
  must feed normalized events and apply the returned state.
- Offsets are character-indexed, not grapheme-cluster aware; a combining
  sequence or an emoji ZWJ sequence is several offsets.
- The state has no sticky desired-column field, so each vertical move derives
  the preferred column from the caret. A single move keeps the column and
  clamps it to the target line, but repeated moves across a short line do not
  remember the original column.
- No word wrapping, no word-wise caret movement, no undo/redo, and no
  horizontal scrolling beyond characters-per-column.
- `copy` and `cut` return clipboard payloads only; `cut_state` removes the
  selection. There is no clipboard permission or failure model in this
  package.
- `key_event` reduces keyboard events only. Committed IME text and paste go
  through `insert_text`, `paste`, or `commit_composition`.
- Composition supports one preedit range and one selection; there is no clause
  or segmentation model. Composing over a selection is rejected rather than
  replacing it.
- Page moves default to 10 lines unless the caller uses
  `key_event_with_page`.
