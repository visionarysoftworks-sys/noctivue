# unicode-normalization

Unicode Normalization - Normalize text using Unicode normalization forms.

Priority: **P1 - Launch differentiator**. Domain: Text, Unicode & Internationalization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- NormalizationForm (NFC, NFD, NFKC, NFKD)
- normalize(text, form)
- is_normalized(text, form)
- quick_check(text, form)
- normalization_required(text)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
