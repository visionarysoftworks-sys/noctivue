# code-formatter

A small, predictable formatter: trailing-whitespace trimming, indent
normalization and final-newline normalization, with a scanner that never
rewrites inside string literals, char literals or comments.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## Public API

Import the barrel (`lib/main.nv`); items are also available under the
`rules`, `lines`, `format`, `diff` and `api` namespaces.

| Item | Signature | Meaning |
| --- | --- | --- |
| `FormatRule` | enum `TrimTrailing`, `NormalizeIndent`, `OneTrailingNewline` | Unit variants are declared `Name()` and used bare. |
| `rule_name` / `rule_from_name` | `(FormatRule) -> String` / `(String) -> Option<FormatRule>` | Stable names: `trim-trailing`, `normalize-indent`, `one-trailing-newline`. |
| `default_rules` / `rule_names` | rule lists | The default order and its names. |
| `trim_trailing` | `(String) -> String` | Remove trailing code whitespace per line; literal/comment content is kept. |
| `normalize_indent` | `(String) -> String` | Expand leading tabs to 4-column stops as spaces; literal continuations untouched. |
| `one_trailing_newline` | `(String) -> String` | Exactly one final `\n`; empty text stays empty. |
| `format_source` | `(String, [FormatRule]) -> String` | Apply rules in the caller's order. |
| `format_default` | `(String) -> String` | Trim, indent, one newline. |
| `is_idempotent` | `(String, [FormatRule]) -> Bool` | Formatting twice equals formatting once. |
| `diff` | `(String, String) -> [String]` | Marker-prefixed changed lines. |
| `is_unchanged` | `(String, String) -> Bool` | Full text equality. |
| metadata | `package_name`, `package_priority`, `capabilities`, `capability_count` | The contract surface as data. |

The `scan` and `text` modules are internal plumbing, exported only because
the linker drops private items of dependency files.

## What is preserved

A line scanner tracks `"` strings, `'` char literals (with `\` escapes) and
`#` comments across lines. Whitespace inside any of them is content, so:

- `let s = "a  "` keeps its two spaces;
- `x = 1  # note  ` keeps the comment's spaces;
- an unterminated string keeps its trailing spaces and suppresses indent
  normalization on following lines.

Only code whitespace is affected.

## Indentation

Leading tabs expand to 4-column tab stops (`\t` at column 2 goes to column
4); leading spaces count as one column each; the leading run is re-emitted
as spaces. Inner tabs are left alone.

## Diff

Line-by-line by index, not a minimal edit script: unchanged lines are
omitted, a changed line emits `-old` then `+new`, and a one-sided line
emits its single marker. The final line terminator is not a line, so a
trailing-newline-only change produces no entries - `is_unchanged` still
reports it.

## Example

Run from the package root:

    noct run examples/minimal.nv

(The example formats a tab-indented snippet with a preserved comment,
prints the before/after texts, the changed lines, idempotence and the rule
names.)

## Tests

    noct test

The suite covers trim behaviour on code vs strings vs comments vs escaped
quotes vs unterminated strings, tab-stop indentation and literal
continuations, trailing-newline normalization, rule name round trips and
default order, diff markers and one-sided lines, the default pipeline,
caller rule order, idempotence, and the barrel surface.

## Language notes

- `state` is a contextual keyword, so the scanner state local is
  `scanner_state` and the `ScanResult` field is `end_state`.
- `list_append_builtin` is the language's list-growth primitive
  (interpreter and type checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- The formatter never parses Noctivue: it is a line scanner, so it stays
  total on malformed input.
