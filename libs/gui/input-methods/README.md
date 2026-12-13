# gui_input_methods

Composition, preedit, and commit contracts for input methods (IME) in the
Noctivue GUI feature libraries. It models the state an editable widget needs
while a platform input method is composing text: the preedit string, a
validated caret, a validated selection, commit insertion, cancellation, and an
explicit report of what a platform adapter actually supports. It is
deliberately **renderer-free and platform-free**: no candidate window drawing,
no native IME calls, no widget tree, and no focus management live here.

Version `0.0.2` adds the focus handoff. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports five namespaces:

| Namespace | What it provides |
| --- | --- |
| `text` | Character-indexed helpers: `text_length`, `text_is_empty`, `text_slice`, `text_insert`, `text_char_at`. Offsets count runtime `Char` values, not bytes. |
| `range` | `TextRange` (a half-open `[start, end)` span) with `range`, `caret`, `range_length`, `range_is_caret`, `range_eq`, `range_contains`, `range_describe`, `validate_range`, `range_text`. |
| `capabilities` | `PlatformFeature`, `PlatformCapabilities`, `SurroundingText`, `CandidateWindow`; `no_capabilities`, `full_capabilities`, `platform_capabilities`, `all_features`, `feature_name/from_name`, `supports`, `require_support`, `supported_features`, `describe`, and the gated `candidate_window` / `surrounding_text` operations. |
| `composition` | `CompositionState`, `CompositionSession`; `empty_state`, `composition_state`, `validate_state`, `preedit_length`, `caret_offset`, `has_selection`, `state_describe`, `set_preedit`, `move_caret`, `set_selection`, `start`, `validate`, `update`, `set_session_preedit`, `move_session_caret`, `set_session_selection`, `commit`, `cancel`, `preview`. |
| `mapping` | `InputOutcome`, `MappedInput`; `outcome_name`, `outcome_from_name`, `apply_text`, `apply_key`, `apply` for `gui_event_routing::event::Event` values. |

## Minimal example

```noctivue
import capabilities
import composition
import mapping
import gui_event_routing::event

fn main():
    let caps = capabilities::full_capabilities()
    match composition::start("Hello world", 6):
        Ok(session):
            match event::text_preedit("にほん"):
                Ok(preedit_event):
                    match mapping::apply(session, caps, preedit_event):
                        Ok(mapped): println(mapping::outcome_name(mapped.outcome))
                        Err(e): println(e)
                Err(e): println(e)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, running example: it reports capabilities,
starts a composition, applies a preedit, previews the overlaid text, moves the
preedit caret with an arrow key, commits `日本`, cancels, and shows a capability
refusal:

    noct run examples/minimal.nv

Output:

```text
capabilities: preedit,commit,surrounding_text,candidate_window,cursor_position,delete_surrounding
preedit outcome: updated
preview: Hello にほんworld
arrow outcome: updated
commit outcome: committed
text: Hello 日本world
caret: 8
cancel outcome: cancelled
refused: platform does not support `preedit`
```

## Tests

    noct test

Five files cover text/range behavior (`range_test`), composition state and
session behavior (`composition_test`), capability reporting and refusal
(`capabilities_test`), event mapping (`mapping_test`), and the package entry
point (`entry_test`), and focus/key routing (`focus_handoff_test`). The suite runs
`6 passed, 0 failed, 0 skipped`.

## Direct dependencies

- `gui_event_routing: =0.0.1` (tier native) - `event::Event`, `TextEvent`,
  `KeyEvent`, and lifecycle payloads consumed by `mapping`.
- `gui_widget_core: =0.0.2` (tier native) - `identity::WidgetId`,
  `composition::WidgetArena`, `semantics`, and `state` used by the focus
  handoff tests.
- `gui_focus_management: =0.0.2` (tier native) - focus ring and Tab/Shift+Tab
  traversal consumed by `focus_handoff`.

All are registry dependencies pinned with `=`. There are no `path:` or `git:`
dependencies in the manifest, and the lock records the full transitive closure.

## Model and rules

- **Ranges are half-open and character-indexed.** `TextRange { start, end }`
  covers `[start, end)` in runtime `Char` values. A caret is a collapsed range
  (`start == end`). `validate_range` rejects negative text lengths, negative
  starts, inverted ranges, and ends past the text; nothing is clamped.
- **Composition state is validated at construction.** The caret must be
  collapsed, and both the caret and the selection must lie inside the preedit.
  `validate_state` re-checks a hand-built value rather than repairing it.
- **The session owns the committed text and the anchor caret.** `start` rejects
  a caret outside the text. The preedit is an overlay: `preview` inserts it at
  the caret for display without changing the text.
- **Commit inserts at the caret and advances it.** `commit` validates the
  session, rejects empty committed text (cancel is the way to drop a preedit),
  inserts at the caret, moves the caret past the insertion, and clears the
  preedit and selection.
- **Cancel drops the preedit only.** The committed text and the caret are
  untouched.
- **Capabilities are explicit.** `require_support` returns
  `Err("platform does not support `<feature>`")` instead of pretending. The
  candidate-window and surrounding-text constructors refuse on a platform that
  does not report the feature.
- **Event mapping.** A text `Preedit` event replaces the preedit (requires the
  preedit capability); a text `Commit` event commits at the caret (requires the
  commit capability). Key down/repeat: `Escape` cancels, `Enter` commits the
  current preedit, `ArrowLeft`/`ArrowRight`/`Home`/`End` move the preedit caret,
  and other keys leave the session unchanged. A window blur or close cancels.
  Pointer, resize, and unrelated lifecycle events are rejected with a message.
  Every mapping returns a `MappedInput` carrying the next session and an
  `InputOutcome` (`unchanged`, `updated`, `committed`, `cancelled`).

## Ownership and error behavior

- Ranges, capabilities, composition states, sessions, and mapped inputs are
  plain immutable values. Strings are managed by the runtime; lists (feature
  lists) are move-only in native mode, so `supported_features` returns a fresh
  list owned by the caller.
- Nothing is global or implicitly shared: every operation takes its input and
  returns the next value.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid slice/insert bounds, inverted or out-of-range ranges, a non-collapsed
  composition caret, a session caret outside the text, empty committed text,
  unknown feature/outcome names, unsupported platform features, invalid
  candidate pages, and non-mappable events are errors, never silent no-ops.

## Limitations (0.0.2)

- No native IME calls, candidate-window rendering, or platform adapter. An
  adapter must declare `PlatformCapabilities` and feed normalized events in.
- Offsets count runtime `Char` values, not grapheme clusters or bytes. A
  combining sequence is several offsets; a grapheme-aware range is future work.
- The composition has no clause/segmentation model (no per-segment styling or
  underlined conversion clauses), and the selection is a single range.
- No backspace/delete editing of the preedit: text events own text, control keys
  only move or cancel. A widget that wants richer editing can mutate the state
  directly with `move_caret`/`set_selection`/`set_preedit`.
- Commit only inserts; replacing a document selection at the caret is the
  editable widget's job.
- Focus handoff is key-only: `handle_key` moves focus for Tab/Shift+Tab and
  composes every other key, but text events are still routed by the caller to
  `mapping::apply_text`. A focus transfer does not yet cancel an active
  composition.

## 0.0.3 notes

- Route text events through the handoff too, and cancel or hand over an active
  composition when focus moves.
- Grapheme-cluster offsets and preedit clause styling are the next
  correctness improvements for real IMEs.
- Capability reporting should grow only when an adapter has actually
  implemented and accepted a feature; the current set is the contract, not a
  claim about any platform.

- Capability reporting should grow only when an adapter has actually
  implemented and accepted a feature; the current set is the contract, not a
  claim about any platform.
