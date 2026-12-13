# gui_clipboard

Text clipboard read/write capability API with explicit permission and
platform failures, a bounded value model, paste/copy helpers, and a
deterministic test fake for the Noctivue GUI feature libraries.

This package is deliberately **renderer-free and handle-free**: it never
touches the operating-system clipboard. A native adapter owns that service
and reports its permission/platform state through `capability`. The value
model is the contract, and `provider::test_provider()` is the fake tests use.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `capability` | `ClipboardCapability` (`can_read`, `can_write`, `reason`); `available`, `unavailable`, `can_read`, `can_write`, `describe`, `describe_for_adapter` |
| `provider` | `ClipboardProvider` (`capability`, `contents`, `history`, `max_entries`); `max_text_length`, `default_max_entries`, `validate_text`, `new_provider`, `test_provider`, `unavailable_provider`, `read`, `write`, `clear`, `history`, `with_max_entries`, `describe_provider` |
| `edit` | `Pasted` (`text`, `caret`); `paste_into`, `copy_from` over character indices |
| `text` | Internal character-indexed helpers (`char_count`, `char_slice`), exported only because the linker drops private dependency items |

## Minimal example

```noctivue
import edit
import provider

main():
    let clip = provider::test_provider()
    match provider::write(clip, "hello"):
        Ok(written):
            match edit::paste_into(written, "world", 0):
                Ok(pasted): println(pasted.text)
                Err(e): println("cannot paste: {e}")
        Err(e): println("cannot write: {e}")
```

`examples/minimal.nv` is a complete, running example that writes and
re-reads through the fake, watches consecutive identical writes collapse,
pastes at a caret, copies a selection, inspects bounded history, and shows a
denied clipboard failing explicitly:

    noct run examples/minimal.nv

Output:

```text
fresh: clipboard available (read,write) contents:0 history:0 max:8
written: clipboard available (read,write) contents:6 history:1 max:8
read: second
pasted: hellosecond world
caret: 11
copied: econd 
history[0]: third
history[1]: second
denied: clipboard unavailable: permission denied
blocked: clipboard read is not permitted: permission denied
```

## The native adapter

A real OS clipboard lives behind an adapter, not in this package. The
adapter owns the platform handle, maps a missing clipboard service or a
denied permission to `capability::unavailable(reason)`, and returns the same
`Result<T, String>` errors from `provider::read`/`write` that the value model
uses. `capability::describe_for_adapter(capability, profile)` attributes a
report to a `gui_window_management::capability::AdapterProfile` for
diagnostics; window adapter capabilities never grant clipboard access.

## Dependencies

Direct, registry-only dependency (tier native; no `path:` or `git:` sources):

- `gui_window_management: =0.0.1` - the adapter profile used to attribute
  clipboard capability diagnostics to the platform boundary.

## Error and ownership behavior

- Every value is immutable. `write`, `clear`, and `with_max_entries` return a
  new `ClipboardProvider`; the original is untouched. Lists (history) are
  ordinary values.
- `ClipboardCapability` is plain data. Hand-built mixed states are allowed and
  described honestly (`clipboard read-only`, `clipboard write-only`).
- `read` fails with `clipboard is empty` when there is no text, and with
  `clipboard read is not permitted[: reason]` when `can_read` is false.
- `write` refuses when `can_write` is false, and refuses text longer than
  `max_text_length()` (65536 UTF-8 bytes) with the observed size and the limit.
  Consecutive identical writes are deduplicated: the provider is returned
  unchanged.
- History is most-recent-first and bounded by `max_entries` (default 8);
  `with_max_entries` rejects a negative bound and truncates the oldest
  entries. A zero bound keeps contents but stores no history.
- `clear` empties contents and keeps history. It is a local value operation
  and does not consult `can_write`: it never claims the platform clipboard
  changed. An adapter clears the OS clipboard at its own boundary.
- `paste_into` validates the caret against the character length of the target
  before consulting the clipboard; it then propagates read failures. `copy_from`
  validates `start`, inverted ranges, and `end` before slicing.
- Indices in `edit` (and in `text`) count runtime `Char` values, the same unit
  as `string[index]`, never UTF-8 byte offsets. The size limit, by contrast, is
  bytes (`String.length`).
- There is no hidden global state and no native resource, so teardown is just
  dropping the value.

## Limitations

- No OS clipboard access, no renderer, no window handle, no event loop: this is
  a contract plus a deterministic in-memory model for adapters and tests.
- No clipboard formats other than plain text (no images, HTML, or file lists).
- No selection/caret model of its own: `edit` works on a caller-supplied target
  string and caret.
- The fake is single-valued: it does not model concurrent external changes or
  ownership arbitration with other applications.
- `describe_provider` reports UTF-8 byte length of contents, matching the size
  limit.

## Tests

    noct test

Three suites cover capability reporting and refusal, provider limits,
deduplication, bounded history, clearing, paste/copy bounds, clipboard
failures, and character-indexed behavior on multi-byte text.
