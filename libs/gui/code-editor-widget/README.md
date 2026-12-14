# gui_code_editor_widget

A line-oriented code-editor model for the Noctivue GUI feature libraries. It
holds a document as a list of lines with a caret and a flat selection, and adds
the editing surface a code editor widget needs: multi-line insertion and
deletion, indentation and comment commands, line moves and duplication,
syntax-span input clipped to a window, viewport virtualization, clipboard
actions, IME composition, and an accessible-text projection.

It is deliberately **renderer-free and platform-free**: no drawing, no native
text view, no clipboard or IME calls, and no widget tree live here. A native
adapter decodes platform input into text and key events and applies the pure
transitions in this package.

Version `0.0.1` is the first contract and is pre-stability.

## Public surface

One `lib/main.nv` re-exports seven namespaces:

| Namespace | What it provides |
| --- | --- |
| `document` | `CodeDocument`, `Line`, `Position`, `LineRange`; `empty_document`, `from_text`, `to_text`, `line_count`, `line_length`, `line_text`, `line_at`, `line_start`, `line_end`, `total_length`, `caret_offset`, `caret_position`, `offset_of`, `position_of`, `has_selection`, `selection_text`, `validate`, `normalized`, `set_document_text`, `set_caret`, `set_caret_offset`, `set_selection`, `select_all`, `selection_line_range`, `line_range_count`, `describe`, `to_accessible_text`. |
| `editing` | `insert_text`, `newline`, `newline_indented`, `delete_selection`, `backspace`, `delete_forward`. |
| `commands` | `indent`, `indent_with`, `unindent`, `unindent_with`, `toggle_comment`, `move_line_up`, `move_line_down`, `duplicate_line`, `delete_lines`. |
| `syntax` | `SyntaxSpan`; `syntax_span`, `validate_span`, `span_length`, `span_is_empty`, `describe_span`, `spans_for_window`, `spans_for_line`. |
| `viewport` | `Viewport`, `VisibleRows`; `viewport`, `validate_viewport`, `viewport_for_height`, `viewport_for_font`, `visible_window`, `visible_rows_count`, `visible_rows_contains`, `scroll_to_caret`, `visible_height`, `describe_rows`, `describe_viewport`. |
| `clipboard` | `copy`, `cut`, `cut_document`, `paste`, `copy_to_provider`, `paste_from_provider`. |
| `ime` | `ime_session`, `ime_preview`, `apply_ime`. |

The internal `chars` module holds character-indexed string helpers and is not
re-exported at the entry point. Functions documented as `INTERNAL` (in
`document`, `editing`, and `commands`) are exported only because the linker
drops private helpers of dependency files; they are not part of the stable
surface.

## Minimal example

```noctivue
import document
import commands

fn main():
    var code = document::from_text("fn main():\nreturn")
    code = commands::indent(code)
    println(document::describe(code))
```

`examples/minimal.nv` is a complete, running example: it seeds a document from
source text, indents a body line, toggles a comment, enters and removes an
indented line, moves and duplicates lines, copies a line, clips syntax spans to
a window, scrolls the caret into a viewport, derives a line height from a
typography request, composes an IME preedit, and prints accessible text.

    noct run examples/minimal.nv

Output:

```text
start: lines=3 caret=2:6 selection=34..34 text("fn greet(name):\nprint(name)\nreturn")
indent: lines=3 caret=1:4 selection=20..20 text("fn greet(name):\n    print(name)\nreturn")
comment: lines=3 caret=1:5 selection=21..21 text("fn greet(name):\n    #print(name)\nreturn")
enter: lines=4 caret=2:4 selection=36..36 text("fn greet(name):\n    print(name)\n    \nreturn")
trim: lines=3 caret=2:4 selection=36..36 text("fn greet(name):\n    print(name)\nreturn")
lines: lines=4 caret=1:0 selection=16..16 text("    print(name)\nfn greet(name):\nfn greet(name):\nreturn")
copy:     print(name)
spans in window: 4
rows: rows=0..2
scrolled: first_line=0 visible=2 line_height=18
font line height: 18
ime: lines=4 caret=1:1 selection=17..17 text("    print(name)\nにfn greet(name):\nfn greet(name):\nreturn")
accessible:     print(name)
fn greet(name):
fn greet(name):
return
[caret 2:1 of 4 lines, no selection]
```

## Tests

    noct test

Eight files cover the document model and offset round-trips
(`document_test`), multi-line editing (`editing_test`), the line commands and
their selection remapping (`commands_test`), syntax-span validation and
clipping (`syntax_test`), viewport bounding and scrolling (`viewport_test`),
clipboard payloads and the provider bridge (`clipboard_test`), IME composition
(`ime_test`), and the package entry point (`entry_test`). The suite runs
`8 passed, 0 failed, 0 skipped`.

## Direct dependencies

All four are registry dependencies pinned with `=`, tier `native`:

- `gui_text_area: =0.0.1` - its scrolling model supplies the whole-line
  capacity math used by `viewport::viewport_for_height`, so the code editor and
  the text area agree on how many lines fit in a pixel height.
- `gui_typography: =0.0.1` - `font::FontRequest` and the estimated line height
  used by `viewport::viewport_for_font`.
- `gui_clipboard: =0.0.1` - the `ClipboardProvider` value model behind
  `clipboard::copy_to_provider` and `clipboard::paste_from_provider`; a native
  adapter backs it with the OS clipboard.
- `gui_input_methods: =0.0.2` - `composition::CompositionSession`, the IME
  preedit model consumed by `ime::ime_session`, `ime::ime_preview`, and
  `ime::apply_ime`.

There are no `path:` or `git:` dependencies in the manifest, and the lock
records the full transitive closure. The shared contract modules used alongside
them arrive through that same closure.

## Model and rules

- **Offsets count characters.** Caret column, selection, and syntax spans are
  runtime `Char` indices, the same unit as `string[index]`, not bytes or
  grapheme clusters.
- **The document is lines plus a caret plus a selection.** `lines` never
  contains a line break; `to_text` joins with `\n`. `from_text` normalizes
  `\r\n` and `\r` to `\n`, splits, and leaves the caret at the end.
- **Invariants are explicit.** A well-formed document has at least one line,
  no embedded line breaks, a caret on a real line within its length, and an
  ordered selection inside the text. `validate` re-checks a hand-built document
  without repairing it; `normalized` clamps it before an edit, so no operation
  panics.
- **Positions and offsets are fallible.** `offset_of` and `position_of` return
  `Result<_, String>` with a named error for a negative or out-of-range line,
  column, or offset. They never clamp; `line_start`, `line_end`, `line_length`,
  and `line_text` are the total, clamping queries.
- **The selection is half-open.** `selection_start..selection_end` covers
  `[start, end)`. `set_selection` puts the caret at the end; `set_caret` and
  `set_caret_offset` collapse it.
- **Edits replace the selection.** `insert_text`, `newline`,
  `newline_indented`, `backspace`, `delete_forward`, `delete_selection`, and
  `paste` delete an active selection first, then edit at the caret; the caret
  collapses after the edit. Backspace and delete forward join lines at a line
  boundary.
- **Line commands transform whole lines and remap the selection.** `indent`,
  `unindent`, `toggle_comment`, `move_line_up`, `move_line_down`,
  `duplicate_line`, and `delete_lines` operate on the lines touched by the
  selection (or the caret line). A selection ending at column zero excludes that
  line. The caret follows its text; a whole-line selection stays whole: its
  start stays at a line start and its exclusive end stays after the block's
  newline.
- **Indentation units are explicit.** `indent` adds four spaces and
  `unindent` removes one tab or up to four spaces. `indent_with` /
  `unindent_with` take a validated unit (non-empty, no line break).
  `toggle_comment` inserts the prefix after leading whitespace, skips blank
  lines, and uncomments only when every non-blank touched line is commented.
- **Syntax spans are input, not parsing.** A `SyntaxSpan` is a validated
  half-open range with a non-empty kind. `spans_for_window` bounds the requested
  line window to the document, clips spans to the visible characters, drops
  structurally invalid spans, and preserves the highlighter's input order.
- **The viewport is virtualized locally.** `Viewport` is `first_line`,
  `visible_lines`, and `line_height`, validated as non-negative/positive.
  `visible_window` returns a half-open bounded row range (a viewport past the
  end keeps the last line visible); `scroll_to_caret` moves the window only as
  far as needed. `gui_virtualized_lists` is the future home of this window
  math; it is not a dependency yet, so the seam is documented in
  `lib/viewport.nv`.
- **Clipboard values are explicit.** `copy`/`cut` return the selection
  payload, `cut_document` applies the cut, `paste` inserts text. The provider
  bridge reports capability and empty-clipboard failures instead of degrading.
- **IME is anchored and stale-safe.** A session must describe the document
  exactly (same text and caret) and the selection must be collapsed;
  `ime_preview` overlays the preedit for display and `apply_ime` commits it.

## `describe` format

`describe` renders one stable line, escaping `\`, `"`, `\n`, `\r`, and `\t` in
the text:

```text
lines=2 caret=1:1 selection=3..3 text("a\nb")
```

`to_accessible_text` keeps the full text and appends one status line with
one-based line and column numbers:

```text
a
b
[caret 2:2 of 2 lines, no selection]
```

## Ownership and error behavior

- Documents, spans, and viewports are plain immutable structs: every operation
  takes its input and returns the next value, with no global or shared mutable
  state. Strings and line lists are managed by the runtime.
- Fallible operations return `Result<T, String>` with a specific message: an
  out-of-range line/column/offset, a caret off a real line, an inverted or
  oversized selection, a document line containing a line break, an empty or
  multi-line indent/comment prefix, an invalid viewport, and a stale or
  selection-crossing IME session are errors, never silent no-ops. Clamping is
  opt-in via `normalized` and the edit helpers, never hidden inside
  `validate`.

## Limitations (0.0.1)

- No renderer, native text view, clipboard, or IME adapter. A platform adapter
  must feed text and events and apply the returned values.
- Offsets are character-indexed, not grapheme-cluster aware; a combining
  sequence or an emoji ZWJ sequence is several offsets.
- There is no tokenizer: syntax spans are supplied by a highlighter. There is
  no undo/redo, word-wise movement, bracket matching, folding, or incremental
  parsing.
- The document has no sticky desired column: the caret stores a line/column,
  and vertical moves are the caller's projection.
- `gui_virtualized_lists` is not published yet; the bounded window here is a
  local implementation and will be replaced by that package without changing
  this package's contract.
- Line-list construction uses the runtime's list append builtin. In this
  checkout that is supported by the interpreter and type checker but not by
  every native backend (see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`), so
  native codegen of the list-building paths is not claimed.
- The language has one flat namespace per compilation. This package gives its
  modules distinct names (`chars` rather than `text`), but composing it in one
  compilation with a package that exports the same module or item names is
  subject to that limitation.
