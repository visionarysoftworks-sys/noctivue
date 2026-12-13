# source-span

Source Span - Represent byte/token ranges in source files consistently.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- SourceSpan { start, end } byte offsets
- new / len / is_empty
- contains(offset) / contains_span
- merge
- slice(text)
- clamp(text_len)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
