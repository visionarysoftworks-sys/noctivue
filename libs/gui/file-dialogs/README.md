# gui_file_dialogs

File and folder dialog contracts for the Noctivue GUI feature libraries: what
to ask for, how to filter it, what came back, and how to fail honestly when the
platform cannot present a picker. It is deliberately **adapter-free**: no
native dialog, window handle, drawing surface, or OS call lives here. A
platform adapter owns the real picker; this package owns the types it accepts
and returns.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports seven namespaces:

| Namespace | What it provides |
| --- | --- |
| `mode` | `FileDialogMode` (`OpenFile`, `SaveFile`, `OpenFolder`); `mode_name`, `mode_from_name`, `mode_allows_multiple`, `mode_is_save`, `mode_is_folder` |
| `filter` | `FileFilter { name, extensions }`; `file_filter`, `all_files_filter`, `validate_filter`, `path_extension`, `filter_matches`, `filters_match`, `describe_filter` |
| `request` | `FileDialogRequest` (title, mode, filters, initial directory, multiple, default name); `dialog_request`, `open_file_request`, `save_file_request`, `open_folder_request`, `validate_request`, `with_filter`, `with_filters`, `with_initial_dir`, `with_multiple`, `with_default_name`, `describe_request` |
| `capability` | `FileDialogCapability { available, reason }`; `available`, `unavailable`, `is_available`, `describe_capability`, `describe_capability_for_adapter` |
| `result` | `FileDialogResult { accepted, cancelled, paths }`; `accepted`, `cancelled`, `validate_result`, `describe_result` |
| `error` | `FileDialogErrorKind` (`DialogUnsupported`, `DialogCancelled`, `DialogInvalid`, `DialogPlatform`); `FileDialogError { kind, message }`; `unsupported_error`, `cancelled_error`, `invalid_error`, `platform_error`, `error_kind_name`, `describe_error`, `is_cancelled` |
| `picker` | `open` (capability-gated entry point) and `fake_picker` (deterministic test double) |

## Minimal example

```noctivue
import capability
import error
import picker
import request
import result

main():
    let dialog = request::open_file_request("Open notes")
    let ready = capability::available()
    println(capability::describe_capability(ready))
    let chosen = ["notes.nv"]
    match picker::fake_picker(dialog, chosen):
        Ok(outcome): println(result::describe_result(outcome))
        Err(problem): println(error::describe_error(problem))
```

`examples/minimal.nv` is a complete, running example: it builds a filtered,
multi-select request, reports capabilities, runs the fake picker, cancels,
and shows unsupported, invalid, and platform errors:

    noct run examples/minimal.nv

Output:

```text
request: open-file "Open sources" filters:1 multiple dir:C:\work
capability: file picker available
denied: file picker unavailable: sandbox denies file access
picked: accepted notes.nv draft.noct
dismissed: cancelled
blocked: unsupported: sandbox denies file access
refused: invalid: this file dialog request allows only one path
adapter: platform: no native file picker adapter is attached
```

## Dependencies

Direct, registry-only dependency (tier native; no `path:` or `git:` sources):

- `gui_window_management: =0.0.1` - `capability::describe_capability_for_adapter`
  attributes a picker report to the window adapter that owns OS services.
  Window feature flags never grant picker access; the profile only names the
  adapter.

`strings` is a bundled standard-library module, not a package dependency.

## Requests, filters, and results

- A **filter** is a display name and bare extensions (`nv`, not `.nv`). Names
  must be non-empty, extensions must be non-empty single suffixes without
  dots, wildcards, or path separators, and no extension may repeat. An empty
  extension list is the conventional "all files" filter and matches every
  path.
- A **request** is valid when its title is non-empty, filter names are unique,
  a save request does not ask for multiple paths, and `default_name` is empty
  outside save mode. Every builder re-validates the whole request.
- A **result** is valid when exactly one of `accepted`/`cancelled` is set, an
  accepted result has at least one non-empty path, a cancelled result has
  none, several paths were allowed by the request, and every file path matches
  at least one request filter. Folder mode ignores file filters.

## Error and ownership behavior

- Every value is immutable. Builders return a new request; the original is
  untouched.
- Fallible operations return `Result<T, String>` (validation) or
  `Result<T, FileDialogError>` (picking) with a specific message. Nothing is
  silently repaired: a malformed filter, an impossible result, or an
  unavailable platform is an explicit failure.
- `picker::open` never fabricates a path. An unavailable capability is an
  `unsupported` error naming the reason; an available capability with no
  attached native adapter is a `platform` error. A real adapter replaces the
  latter with user interaction.
- `picker::fake_picker` is the deterministic test double: an empty choice is a
  cancellation, and a non-empty choice is validated exactly like a real result
  (multiple rejection, filter matching, non-empty paths).
- Enums are move-only values in Noctivue; pass a value on rather than reusing
  it after a call that consumes it.
- There is no hidden global state and no native resource, so there is no
  teardown beyond dropping the value. An adapter that owns a native dialog is
  responsible for closing it.

## Limitations

- No native picker is implemented: `picker::open` is the platform-neutral gate,
  not a dialog. Only an adapter on a real platform can present one.
- Extension matching is exact and case-sensitive. A case-insensitive file
  system is the adapter's concern.
- Compound suffixes are not modeled: an extension may not contain a dot
  (`tar.gz` is rejected). Register separate suffixes or one filter per shape.
- Filters are ignored for folder mode: directories are not files.
- `initial_dir` and `default_name` are uninterpreted adapter data; this package
  does not check that they exist or sanitize them.
- No dialog lifecycle or pending state: a `FileDialogResult` is terminal, and
  `validate_result` rejects a value that is neither accepted nor cancelled.
- Noctivue's flat import namespace merges enum variants by name. The error-kind
  variants are prefixed (`DialogCancelled`, ...) so they do not shadow unrelated
  event enums; still, a program linking many packages should qualify or isolate
  its matches.
- Native codegen is not verified: the `gui_widget_core` dependency currently
  hits the documented NIR `ListIndex` gap. `noct test` and `noct run` (the
  interpreter path) are the verified workflows.

## Tests

    noct test

Eight suites cover mode names and rules, filter validation and matching,
request builders and cross-field rules, capability reporting and adapter
attribution, result constructors and validation, error kinds, the picker seam
(unsupported capability, platform refusal, cancellation, and the fake picker),
and one surface suite that imports every namespace together.
