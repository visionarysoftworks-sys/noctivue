# unicode-normalization

Unicode normalization (NFC, NFD, NFKC, NFKD) for Noctivue strings, with a
small, explicit, documented character table instead of the full Unicode
database.

Priority: **P1 - Launch differentiator**. Domain: Text, Unicode & Internationalization.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import unicode_normalization`, or a module directly
(`form`, `normalization`, `tables`).

| Function | Signature | Notes |
| --- | --- | --- |
| `NormalizationForm` | `enum: NFC() NFD() NFKC() NFKD()` | Use variants bare: `NFC`. |
| `form_name` | `fn form_name(form: NormalizationForm) -> String` | `"NFC"` etc. |
| `form_from_name` | `fn form_from_name(name: String) -> Result<NormalizationForm, String>` | Case-sensitive. |
| `normalize` | `fn normalize(text: String, form: NormalizationForm) -> Result<String, String>` | `Err` for unsupported code points. |
| `is_normalized` | `fn is_normalized(text: String, form: NormalizationForm) -> Bool` | `false` when unsupported. |
| `quick_check` | `fn quick_check(text: String, form: NormalizationForm) -> String` | `"yes"`, `"no"` or `"maybe"`. |
| `normalization_required` | `fn normalization_required(text: String) -> Bool` | Form-independent. |

## Supported subset

Full normalization needs the Unicode Character Database. This package ships an
explicit table (in `lib/tables.nv`) and is honest about the boundary:

- **Supported**: ASCII; the combining marks U+0300, U+0301, U+0302, U+0303,
  U+0304, U+0306, U+0307, U+0308, U+030A, U+030B, U+030C, U+0327, U+0328; every
  code point with a table row.
- **Canonical rows**: Latin-1 accented letters (`À`..`ÿ`) and a selection of
  Latin Extended-A letters (`Ā`, `Ą`, `Ć`, `Č`, `Ē`, `Ę`, `İ`, `Ń`, `Ō`, `Š`,
  `Ū`, `Ů`, `Ź`, `Ż`, `Ž` and their lowercase forms), plus the Angstrom sign.
- **Compatibility rows** (NFKC/NFKD only): no-break space, `ª`, `º`, `¹²³`,
  `Ĳ`, `ĳ`, `Ⅰ`, `ⅰ`, circled `①`, `ﬁ`, `ﬂ`, fullwidth `Ａ`, `ａ`.
- **Unsupported**: every other code point. `normalize` returns
  `Err("unsupported code point \`X\`: not in the normalization subset")` - it
  never passes one through as if the table were complete.

A compatibility-only character is canonically stable: `normalize("ﬁ", NFC)`
returns `"ﬁ"`, while `normalize("ﬁ", NFKC)` returns `"fi"`.

## Semantics

`normalize` runs the standard three phases: decompose (canonical always,
compatibility only for NFKC/NFKD), canonically order combining marks by
combining class (stable, cedilla/ogonek class 202 before the class-230 marks),
and for NFC/NFKC compose a starter with an unblocked mark. A mark is blocked
when an earlier mark has class 0 or a class greater than or equal to its own.

`quick_check` is the fast tri-state pre-check:

- `"no"`: a character has a decomposition for this form, or marks are out of
  canonical order - definitely not normalized;
- `"maybe"`: a mark could compose (NFC/NFKC), or an unsupported code point
  leaves the answer open;
- `"yes"`: everything checked is stable.

`is_normalized` is exact for the subset (it compares `normalize`'s result with
the input) and returns `false` when normalization cannot be decided.
`normalization_required` is form-independent: true for a decomposable
character, a combining mark, or an unsupported code point (treated
conservatively).

## Example

```nv
import unicode_normalization

match unicode_normalization::normalize("e\u{301}", unicode_normalization::NFC):
    Ok(text): println(text)
    Err(e): println(e)
```

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Tests

    noct test

Five suites cover canonical decomposition/composition, ordering and
idempotence, compatibility forms, quick check/normalization_required, and the
documented subset boundary.

## Dependencies

None beyond the language core. List building uses the interpreter/typecheck
builtin `list_append_builtin`, so the package is verified with `noct test` and
`noct run`.
