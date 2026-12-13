# code-formatter

Code Formatter - Provide code formatter tooling for reproducible, secure and ergonomic development workflows, with machine-readable output.

Priority: **P0 - Launch critical**. Domain: Developer Tools, Build & Package Ecosystem.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- FormatRule
- format_source(text, rules)
- indent / normalize_whitespace / trailing_newline
- idempotent(format)
- FormatDiff
- preserve strings and comments

## Dependencies

Build after: source-span.

## Tests

    noct test
