# gui_rich_text_editor

Rich text document model for the Noctivue GUI feature libraries. It models
what a rich text editor widget needs: paragraphs made of styled runs, a caret
and half-open selection over the document's plain text, formatting marks,
insertion/deletion and mark commands, clipboard integration, IME composition,
a style projection onto typography roles, and an accessibility text model.

It is deliberately **renderer-free and platform-free**: no drawing, no native
text view, no widget tree, and no OS clipboard or IME calls live here. Native
adapters decode platform input and apply the pure transitions in this package.

Version `0.0.1` is the first contract and is pre-stability.

## Public surface

One `lib/main.nv` re-exports ten namespaces:

| Namespace | What it provides |
| --- | --- |
| `mark` | `Mark` (`Bold`, `Italic`, `Underline`, `Code`); `mark_name`, `mark_from_name`, `mark_known`, `mark_order`, `mark_eq`. |
| `run` | `Run`, `RunSplit`; `make_run`, `run_plain`, `carrier`, `validate_run`, `run_is_carrier`, `run_length`, `run_has_mark`, `run_with_marks`, `marks_key`, `marks_contains`, `marks_canonical`, `marks_add`, `marks_remove`, `validate_marks`, `split_runs`, `runs_concat`, `describe_run`. |
| `paragraph` | `Paragraph`; `empty_paragraph`, `paragraph`, `paragraph_text`, `paragraph_length`, `paragraph_run_count`, `paragraph_has_carrier`, `paragraph_carrier_offset`, `validate_paragraph`, `paragraph_normalize`. |
| `document` | `Document`, `Location`; `empty_document`, `document`, `document_from_text`, `document_from_paragraphs`, `plain_text`, `document_length`, `paragraph_offset`, `locate_offset`, `offset_of`, `has_carrier`, `carrier_marks`, `remove_carrier`, `validate_document`, `remove_range`, `escape_text`, `describe`. |
| `selection` | `has_selection`, `set_selection`, `move_caret`, `select_all`, `plain_text_range`, `line_of_offset`, `document_line_count`, `caret_line`, `caret_column`. |
| `editing` | `normalize_newlines`, `marks_at`, `insert_text`, `delete_selection`, `backspace`, `delete_forward`, `toggle_mark`, `paste`. |
| `clipboard` | `CutResult`; `copy_selection`, `cut_selection`, `copy_to_provider`, `paste_from_provider`, `cut_to_provider`. |
| `ime` | `document_ime_session`, `apply_ime`, `ime_preview_text`. |
| `style` | `StyledRun`; `style_role`, `style_runs`, `styled_runs_text`, `style_font_request`, `describe_styled_run`. |
| `access` | `accessible_role`, `accessible_name`, `accessible_value`, `to_accessible_text`. |

## Minimal example

```noctivue
import document
import selection
import editing
import mark

fn main():
    let greeting = document::document_from_text("Hello world")
    let chosen = selection::select_all(greeting)
    match chosen:
        Ok(selected):
            match editing::toggle_mark(selected, mark::Bold):
                Ok(bolded): println(document::describe(bolded))
                Err(e): println(e)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, running example; it seeds a two-paragraph
document, bolds a selection, replaces it with multi-line marked text, copies and
pastes, groups style runs, composes and applies an IME preedit, projects
accessibility, and leaves a pending mark carrier:

    noct run examples/minimal.nv

Output:

```text
start: document paragraphs=2 runs=2 text("Hello world\nSecond line") caret=23 selection=23..23
bold: document paragraphs=2 runs=3 text("Hello world\nSecond line") caret=5 selection=0..5
edited: document paragraphs=3 runs=4 text("Hi\nHello world\nSecond line") caret=8 selection=8..8
copied: Hi
pasted: document paragraphs=3 runs=4 text("!\nHello world\nSecond line") caret=1 selection=1..1
styled runs: 4
styled: styled("Hi", bold, strong)
styled: styled("\n", none, body)
styled: styled("Hello", bold, strong)
styled: styled(" world\nSecond line", none, body)
styled round trip: true
preview: Hi
HelloX world
Second line
applied: document paragraphs=3 runs=4 text("Hi\nHelloX world\nSecond line") caret=9 selection=9..9
a11y: text-editor name("Rich text editor") value("Hi\nHello world\nSecond line") caret=8 selection=8..8
carrier: run("", bold,italic)
```

## Tests

    noct test

Twelve files cover marks (`mark_test`), runs and mark lists (`run_test`),
paragraphs (`paragraph_test`), the document offset model and validation
(`document_test`), editing and paragraph splitting (`editing_test`), mark
toggling on selections and carets (`mark_edit_test`), selection and line
queries (`selection_test`), clipboard and provider adapters (`clipboard_test`),
IME sessions (`ime_test`), style grouping and typography requests
(`style_test`), accessibility (`access_test`), and the package entry point
(`entry_test`). The suite runs `12 passed, 0 failed, 0 skipped`.

## Direct dependencies

- `gui_text_area: =0.0.1` (tier native) - the line model used by
  `line_of_offset`, `document_line_count`, and the caret line/column queries.
- `gui_typography: =0.0.1` (tier native) - `FontRequest` and the font style,
  weight, and size vocabulary behind `style_font_request`.
- `gui_clipboard: =0.0.1` (tier native) - the text clipboard provider contract
  and deterministic test fake behind `copy_to_provider`,
  `paste_from_provider`, and `cut_to_provider`.
- `gui_input_methods: =0.0.2` (tier native) - `CompositionSession` and the
  preedit/caret/selection state machine behind `apply_ime`.

All four are registry dependencies pinned with `=`. There are no `path:` or
`git:` dependencies in the manifest, and the lock records the full transitive
closure.

## Model and rules

- **Offsets count characters.** Caret, selection, paragraph, and range offsets
  are runtime `Char` indices, the same unit as `string[index]`, not bytes or
  grapheme clusters.
- **Paragraphs are lines.** Paragraph texts are joined by one `\n` separator in
  the plain text; the separator belongs to no paragraph. Paragraph `i` starts
  at `paragraph_offset(document, i)`. A newline offset belongs to the
  paragraph before it; the offset just after a newline belongs to the next one.
- **The selection is half-open.** `selection_start..selection_end` covers
  `[start, end)`. A collapsed selection has `caret == selection_start`; a
  non-collapsed one has the caret on one of its edges. `set_selection` puts
  the caret at the end.
- **Marks are canonical names.** A run's marks are `bold`, `italic`,
  `underline`, `code`, unique and in that order. `make_run` canonicalizes
  input order; `validate_marks` rejects unknown, duplicate, or unordered names.
- **Runs never contain line breaks.** `make_run` rejects `\n`/`\r`; paragraph
  splitting is `insert_text`'s job.
- **Carriers hold pending marks.** An empty run is a mark carrier for the next
  inserted text. A valid document has at most one, at the caret of a collapsed
  selection. `toggle_mark` at a caret creates one (even with an empty mark set,
  which explicitly clears formatting); insertion consumes it.
- **Validation is fail-closed.** `validate_document` re-checks paragraphs,
  caret, half-open selection, caret/selection consistency, and carrier
  placement without repairing anything. Constructors produce valid values;
  hand-built values are rejected with a specific message.
- **Insertion replaces the selection.** `insert_text`, `paste`, and
  `apply_ime` delete the selection first, split the text on `\n` (platform
  line endings normalize to `\n`), and take the marks in effect at the
  insertion point: pending marks first, then the first selected character's
  marks, then the marks at the caret. The caret collapses after the text. A
  trailing `\n` leaves the marks pending on the next line.
- **`marks_at` is continuation-first.** It returns pending carrier marks,
  otherwise the marks of the character before the offset (typing continues the
  run on the left), otherwise the first run's marks. A paragraph separator
  carries no marks, so a caret at a paragraph start has none unless a carrier
  is present.
- **`toggle_mark` is standard.** Over a selection, if every selected character
  already has the mark it is removed, otherwise added; runs split at the
  selection edges and keep their other marks. At a caret it only records
  pending marks.
- **Clipboard text is plain.** Copy and cut carry no formatting; a text
  clipboard cannot. Provider adapters report capability and size failures
  unchanged.
- **IME is anchored and stale-safe.** `document_ime_session` starts a session
  over the plain text at the selection start. `apply_ime` rejects a session
  whose text no longer matches the document or whose anchor moved, treats an
  empty preedit as a no-op, and otherwise inserts the preedit like
  `insert_text`. `ime_preview_text` overlays a preedit without committing it.
- **Style roles are tokens.** `style_role` is `body` when unmarked, otherwise
  `strong`, `emphasis`, `underline`, and `code` joined with `-` in that order.
  `style_runs` flattens the document into consecutive equal-mark pieces whose
  texts concatenate back to the plain text; paragraph separators are body.
- **Accessibility is a projection.** `to_accessible_text` renders the
  role/name/value model plus caret and selection on one escaped line:
  `text-editor name("Rich text editor") value("a\nb") caret=3 selection=1..3`.
- **Line queries reuse the text-area line model and clamp.** `line_of_offset`
  maps an out-of-range offset to the nearest line instead of failing.

## `describe` format

`describe` renders one stable line, escaping `\`, `"`, `\n`, `\r`, and `\t` in
the text:

```text
document paragraphs=2 runs=3 text("a\nb") caret=3 selection=1..3
```

`paragraphs` counts paragraphs, `runs` counts runs including carriers, and
`selection` is always shown as `start..end`.

## Ownership and error behavior

- Documents, paragraphs, and runs are plain immutable values: every operation
  takes its input and returns the next value, with no global or shared mutable
  state. Lists of runs are rebuilt rather than mutated in place.
- Fallible operations return `Result<T, String>` with a specific message: a
  run containing a line break, an unknown/duplicate/unordered mark, adjacent
  equal runs, more than one carrier, a misplaced carrier, no paragraphs, an
  out-of-range caret or selection, a caret off its selection edge, a bad range,
  an invalid IME session, a stale session, a missing or unavailable clipboard,
  and an empty clipboard or selection are errors, never silent no-ops.
- Platform line endings are the one normalization performed on input
  (`insert_text`, `paste`, `apply_ime`, `document_from_text`).

## Limitations (0.0.1)

- No renderer, native text view, widget tree, clipboard or IME adapter, and no
  undo/redo history. A platform adapter must feed normalized input and apply
  the returned values.
- Offsets are character-indexed, not grapheme-cluster aware; a combining
  sequence or an emoji ZWJ sequence is several offsets.
- The clipboard integration is text-only: formatting marks are not serialized
  or restored.
- A preedit is never stored in the document; only committed preedit text is
  applied. Callers that need an inline preedit keep the base document and
  render `ime_preview_text`.
- `style_role` is a small token vocabulary, not a full theme; underline has no
  typography field and is carried only by the role name.
- The accessibility projection is a string model, not an
  `AccessibleNode` tree or a native accessibility service.
- No word wrapping, word-wise navigation, spell check, tables, images, or
  embedded objects.
