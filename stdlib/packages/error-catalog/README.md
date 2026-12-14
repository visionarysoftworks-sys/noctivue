# error_catalog

Named, documented error definitions with message templates: a registry of
error codes, a severity for each, and rendering that fills `{0}`, `{1}`, ...
placeholders from call-site arguments. It is pure value data: no I/O, no
globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Error Catalog").

## Modules

| Module | Responsibility |
| --- | --- |
| `severity` | `Severity` (`Error`, `Warning`, `Note`, `Help`); `severity_name`, `severity_rank` |
| `catalog` | `ErrorDefinition`, `ErrorCatalog`; `empty_catalog`, `register`, `lookup`, `lookup_name`, `catalog_size`, `codes`, `validate_catalog` |
| `render` | `render(catalog, code, args)` and `render_template(code, template, args)` |
| `defaults` | `default_catalog`: the shipped Noctivue compiler codes |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all five namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`error_catalog`):

```noctivue
import @error_catalog
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import catalog
import defaults
import render
import severity
```

## Example

```noctivue
import catalog
import defaults
import render
import severity

fn main():
    let book = defaults::default_catalog()
    let args = ["assignment", "Int", "String"]
    match render::render(book, "E0200", args):
        Ok(text): println(text)
        Err(e): println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
default catalog: 8 definitions
  E0001
  E0002
  E0003
  E0200
  E0201
  E0203
  E0205
  W0101
E0200: type mismatch in assignment: expected `Int`, found `String`
E0201: unknown identifier `foo`
E0002: tabs and spaces must not be mixed in indentation
Z9999: <unknown error code `Z9999`>
after register: 9 definitions
APP001: config key `theme` is missing; using `dark`
problems: 0
```

## API

| Item | Signature | Meaning |
| --- | --- | --- |
| `Severity` | enum | `Error`, `Warning`, `Note`, `Help` (unit variants, used bare). |
| `severity_name` | `(Severity) -> String` | `error`, `warning`, `note`, `help`. |
| `severity_rank` | `(Severity) -> Int` | `Error` 3, `Warning` 2, `Note` 1, `Help` 0; higher is more severe. |
| `ErrorDefinition` | struct | `{ code: String, name: String, severity: Severity, template: String }`. |
| `ErrorCatalog` | struct | `{ entries: [ErrorDefinition] }`, in insertion order. |
| `empty_catalog` | `() -> ErrorCatalog` | No definitions. |
| `catalog_size` | `(ErrorCatalog) -> Int` | Number of entries. |
| `register` | `(ErrorCatalog, ErrorDefinition) -> Result<ErrorCatalog, String>` | Append, rejecting empties and duplicate code/name. |
| `lookup` | `(ErrorCatalog, String) -> Option<ErrorDefinition>` | First entry with that code. |
| `lookup_name` | `(ErrorCatalog, String) -> Option<ErrorDefinition>` | First entry with that name. |
| `codes` | `(ErrorCatalog) -> [String]` | Every code, sorted ascending; duplicates kept. |
| `validate_catalog` | `(ErrorCatalog) -> [String]` | Structural problems, empty list when well formed. |
| `render` | `(ErrorCatalog, String, [String]) -> Result<String, String>` | Look up a code and fill its template. |
| `render_template` | `(String, String, [String]) -> Result<String, String>` | Fill a template directly (code is only used in error messages). |
| `default_catalog` | `() -> ErrorCatalog` | The eight shipped compiler codes. |

## Template grammar

A template is ordinary text with two special forms:

- `{N}`, where `N` is one or more ASCII digits, is replaced by `args[N]`.
  `{0}` is the first argument; leading zeros are read as a number, so
  `{01}` is argument 1.
- `{{` and `}}` are the only escape: they render a literal `{` and `}`.
  `{{0}}` renders the text `{0}` and consumes no argument.

Anything else passes through unchanged: a brace group that is not a digit
placeholder (`{name}`, `{}`, `{-1}`), a lone `}`, and an unterminated `{` at
the end of the template.

`render` fails, never guesses, when the code is unknown or a `{N}`
placeholder has no argument `N`:

```text
unknown error code `Z9999`
missing argument 5 for error code `E0200`
```

Note that in Noctivue source a literal brace inside a string must be escaped
(`"\{0\}"`), otherwise `{0}` is interpolation of the expression `0`.

## Registering

`register` returns a fresh catalog and rejects, in this check order:

1. an empty `code` - `error definition code must not be empty`;
2. an empty `name` - `error definition name must not be empty`;
3. an empty `template` - `error definition template must not be empty`;
4. a `code` already present - ``duplicate error code `E0200` ``;
5. a `name` already present - ``duplicate error name `type_mismatch` ``.

`severity` is always acceptable: every enum value is a valid severity. The
input catalog is not modified; a rejected definition leaves it as it was.

## Validation

`validate_catalog` reports a hand-built catalog's structural problems in a
deterministic order: entry by entry, and within an entry the empty-field
checks first (`code`, `name`, `template`), then duplicates against every
earlier entry (`code`, then `name`). Messages name the index, for example:

```text
entry 1: empty template
entry 1: duplicate code `E1` (also entry 0)
entry 2: empty code
entry 2: duplicate name `one` (also entry 0)
```

A catalog produced by `register` always validates clean.

## Default catalog

`default_catalog` carries real Noctivue compiler diagnostics, with the
message templates normalized to this package's placeholders:

| Code | Name | Severity | Template |
| --- | --- | --- | --- |
| `E0001` | `lex_invalid_character` | error | ``unrecognised character `{0}` `` |
| `E0002` | `lex_mixed_indentation` | error | `tabs and spaces must not be mixed in indentation` |
| `E0003` | `lex_mismatched_dedent` | error | `dedent does not match any enclosing indentation level` |
| `E0200` | `type_mismatch` | error | ``type mismatch in {0}: expected `{1}`, found `{2}` `` |
| `E0201` | `unknown_identifier` | error | ``unknown identifier `{0}` `` |
| `E0203` | `try_on_non_result` | error | `` `?` applied to non-Result/Option type `{0}` `` |
| `E0205` | `loop_control_outside_loop` | error | `` `{0}` outside of a loop `` |
| `W0101` | `private_item_used` | warning | `` `{0}` is private in imported module `{1}`; add `export` to use it here `` |

## Tests

    noct test

- `tests/severity_test.nv` - names, ranks, total order.
- `tests/register_test.nv` - success, duplicate code, duplicate name,
  empty fields, rejected registration leaves the input intact.
- `tests/lookup_test.nv` - by code, by name, missing keys, first match wins,
  repeated lookups.
- `tests/render_test.nv` - substitution, positional arguments, `{{`/`}}`
  escaping, unknown placeholders untouched, multi-byte text, repeated
  placeholders, `{01}`, missing arguments, unknown code.
- `tests/catalog_test.nv` - size, sorted codes (duplicates kept), validation
  problems and their order.
- `tests/defaults_test.nv` - the shipped catalog is complete, valid and
  renders the real compiler messages.
- `tests/smoke_test.nv` - the package metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh value.
`ErrorDefinition` contains an enum and `ErrorCatalog` contains a list, so
under the language's move rules a caller should treat a catalog as consumed
by a call that returns a new one; the current interpreter copies these
values, so reusing a catalog after a lookup also works. Lookups rebuild a
fresh definition rather than returning the stored one.

Fallible operations return `Result<T, String>` with a specific message -
never a silent default: unknown codes, missing arguments, empty fields and
duplicates are all named errors.

## Limitations

- `register` and `codes` grow lists with `list_append_builtin`, which the
  native backends do not implement yet (interpreter and type check only).
  Native builds of this package are blocked until that builtin lands, the
  same limitation `result::collect` records.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
- Templates are text only: there is no pluralization, formatting or
  conditional logic. A template that needs a value formatted differently
  should be given the already-formatted string as its argument.
- Placeholder indexes are decimal `Int`s, saturated at 1000000000 so a
  pathological digit run cannot overflow; any index past the argument list
  reports a missing argument.
- `codes` keeps duplicates (it is a sorted view, not a set); use
  `validate_catalog` to detect them.
