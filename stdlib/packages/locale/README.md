# locale

Validated locale tags, display names and locale-aware integer formatting for
Noctivue. No environment or OS locale is read: every operation takes the
locale it should use, and `default_locale()` is a documented constant.

Priority: **P0 - Launch critical**. Domain: Text, Unicode & Internationalization.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import locale`, or a module directly
(`locale_core`, `names`, `format`).

### Core (`locale_core`)

```nv
export struct Locale:
    language: String
    script: String
    region: String
```

| Function | Signature | Notes |
| --- | --- | --- |
| `parse` | `fn parse(tag: String) -> Result<Locale, String>` | `language[-script][-region]`, canonicalized. |
| `render` | `fn render(value: Locale) -> String` | `language[-script][-region]`. |
| `validate` | `fn validate(value: Locale) -> Result<(), String>` | Field-level canonical check. |
| `default_locale` | `fn default_locale() -> Locale` | Documented constant `en-US`. |
| `is_valid` | `fn is_valid(tag: String) -> Bool` | `parse(tag)` succeeds. |

Accepted shapes: language 2-3 ASCII letters (lowercased), an optional
4-letter script (Titlecased), and an optional region of 2 letters
(uppercased) or 3 digits. Parsing is case-insensitive: `"EN-us"` renders as
`"en-US"`, `"zh-hans-cn"` as `"zh-Hans-CN"`.

Rejected with a named error: the empty tag, empty subtags (`"en--US"`,
`"en-"`), a one-letter or non-letter language, variants/extensions/private use
(they cannot be represented), a script after a region, duplicate scripts or
regions, and non-ASCII input.

**`default_locale` is `en-US`.** Noctivue code has no environment locale
access, so the default is a documented constant rather than an OS lookup.
Callers that know the user's locale should pass it explicitly.

### Names (`names`)

| Function | Signature | Notes |
| --- | --- | --- |
| `language_name` | `fn language_name(value: Locale) -> String` | English name, or the subtag when unknown. |
| `region_name` | `fn region_name(value: Locale) -> String` | English name, or the subtag when unknown; empty region gives `""`. |

Known languages include English, Spanish, French, German, Italian, Portuguese,
Dutch, Swedish, Danish, Finnish, Norwegian, Polish, Czech, Slovak, Hungarian,
Romanian, Russian, Ukrainian, Greek, Turkish, Arabic, Hebrew, Hindi, Bengali,
Chinese, Japanese, Korean, Vietnamese, Thai, Indonesian, Malay and Swahili.
Unknown languages fall back to their code (`"xx"`), so a caller always gets a
usable string. Regions cover the common ISO 3166-1 alpha-2 codes plus `419`
(Latin America).

### Number formatting (`format`)

`format_number(value: Int, locale: Locale) -> String` groups the decimal
digits. The policy is documented and small, not CLDR data:

| Locales | Separator | Grouping |
| --- | --- | --- |
| `de`, `it`, `es`, `pt`, `nl`, `da`, `el` | `.` | 3 |
| `fr`, `sv`, `fi`, `pl`, `cs`, `ru`, `uk`, `tr` | space | 3 |
| `hi`, `bn`, `mr`, `gu`, `ta`, `te`, `kn`, `ml`, `pa`, `ur`, and `en-IN` | `,` | Indian (last 3, then 2) |
| everything else (including `en-US`) | `,` | 3 |

Examples: `en-US 1234567` -> `1,234,567`; `de-DE` -> `1.234.567`;
`fr-FR` -> `1 234 567`; `en-IN` -> `12,34,567`; `hi-IN 12345678` ->
`1,23,45,678`.

The sign is handled separately from the digits, so both `Int` extremes format
correctly: `-9,223,372,036,854,775,808` and
`9,223,372,036,854,775,807`.

`grouping_separator(locale)` and `uses_indian_grouping(locale)` expose the
policy pieces.

## Example

```nv
import locale

match locale::parse("zh-Hans-CN"):
    Ok(value):
        let tag = locale::render(value)
        println(tag)
    Err(e): println(e)
```

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Tests

    noct test

Four suites cover parsing/rendering/validation and the default locale,
display names, number grouping (including Indian grouping and the `Int`
extremes), and the package metadata.

## Dependencies

None beyond the language core. List building uses the interpreter/typecheck
builtin `list_append_builtin`, so the package is verified with `noct test` and
`noct run`.
