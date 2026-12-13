# gui_typography

Font-family, style, weight, and size requests with a deterministic fallback
chain, pure text metric estimates, measured-width line breaking, and theme
typography integration for the Noctivue GUI feature libraries.

The package is deliberately **platform-free**: nothing here discovers, loads,
shapes, or rasterizes a font. A `FontRequest` is a description that a renderer
or a native adapter may consume later. Version `0.0.1` is the foundation and the
public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports five namespaces:

| Namespace | What it provides |
| --- | --- |
| `font` | `FontStyle` (`Upright`, `Italic`, `Oblique`), `FontRequest`: `font_request`, `default_request`, `validate_request`, `validate_weight`, `validate_size`, `weight_valid`, `weight_name`, `style_from_name`, `style_name`, `style_eq`, `style_is_slanted`, `request_with_family`, `request_with_style`, `request_with_weight`, `request_with_size`, `request_eq`, `describe_request` |
| `fallback` | `FontStack`: `font_stack`, `default_stack`, `stack_families`, `first_available`, `chain_for`, `resolve_request` |
| `metrics` | `TextMetrics`: `char_width`, `text_width`, `line_height`, `height_for_lines`, `line_count_explicit`, `measure` |
| `line_break` | `break_lines`, `measure_wrapped` |
| `theme_adapter` | `default_role`, `role_token`, `role_from_token`, `role_from_style_token`, `role_style`, `line_height_from_theme`, `font_request_from_theme`, `font_request_from_properties` |

`lib/text.nv` holds character-indexed string helpers (`char_count`,
`copy_range`, `split_on`, `split_words`) used internally; it is not re-exported
from `lib/main.nv`. `String.length` counts UTF-8 bytes while `s[i]` indexes
characters, so every walk tracks both.

## Example

```noctivue
import fallback
import font
import line_break
import metrics
import theme_adapter
import gui_theme_engine::theme

fn main():
    let request = match font::font_request("Inter", font::Italic, 600, 16):
        Ok(value): value
        Err(e): panic("bad request: {e}")

    let stack = match fallback::font_stack(["Inter", "system-ui", "sans-serif"]):
        Ok(value): value
        Err(e): panic("bad stack: {e}")
    let family = match fallback::first_available(stack, ["sans-serif", "system-ui"]):
        Ok(value): value
        Err(e): panic("no family: {e}")

    let lines = match line_break::break_lines("The quick brown fox", request, 80):
        Ok(value): value
        Err(e): panic("cannot break: {e}")

    let width = metrics::text_width("Hello, Noctivue!", request)
    println("{family} at {width} units, {lines.length} lines")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output on the default theme:

```text
request: Inter italic 600 16
fallback: system-ui
estimated width: 114, line height: 20
lines at 80 units:
  The quick
  brown
  fox
  jumps
  over the
  lazy dog
theme body: system-ui upright normal 14
```

## Theme integration

`theme_adapter` is the only module that knows the
`typography.<role>.<property>` token naming owned by `gui_theme_engine`:
`family` (text), `size` (length), `weight` (number), and `line-height`
(length). A widget's `StyleToken` property may name a typography token
(`typography.title.size` or `typography.title`), in which case that role is
used; otherwise the `body` role applies. Unknown roles are the theme engine's
missing-token errors, never silent substitutes.

## Tests

    noct test

Five suites cover weight/size validation, fallback selection and exhaustion,
metric monotonicity, line breaking, and theme token integration.

## Direct dependencies

- `gui_widget_core =0.0.2` (registry) for the ordered widget property bag.
- `gui_theme_engine =0.0.1` (registry) for typography tokens and themes.

Both are exact registry versions; there is no `path:` or `git:` source. Tier is
native.

## Error and ownership behavior

- Every value is immutable data. Constructors and edits return new values;
  nothing is global or implicitly shared, and two requests or themes can
  coexist in one process.
- Validation is explicit and total: `font_request`, `validate_request`,
  `request_with_weight`, and `request_with_size` return
  `Result<_, String>` instead of clamping. Weight must be in `1..=1000`, size
  must be positive, and a family must be non-empty.
- Fallback exhaustion is a named error:
  `font-family-exhausted: none of [<chain>] is available`. Family matching is
  exact and case-sensitive, and the first family in stack order wins.
- Line breaking rejects a non-positive width
  (`line width must be positive, got <n>`); a word wider than the limit is
  hard-broken by characters so every line makes progress.
- Metrics assume a validated request. They never fail and never touch a
  platform font.

## Limitations (0.0.1)

- **Metrics are estimates.** No font is loaded and no glyph is measured:
  kerning, ligatures, shaping, bidirectional reordering, and script-specific
  advances are ignored. The model is documented in `lib/metrics.nv` (advance in
  milli-em per character, a linear weight factor, 1.25 em line height) and is
  intentionally monotone, but adapters should replace it with real font
  metrics when they become available.
- **No platform font loading.** The package does not enumerate, load, or shape
  fonts; callers supply the available family names to `fallback`.
- The theme carries no style axis, so theme-resolved requests are upright.
- Character indexing counts runtime `Char` values, not grapheme clusters;
  combining marks and emoji sequences may be measured per code point.
- Enum variants live in a flat namespace. `FontStyle` uses `Upright` to avoid
  colliding with the many existing `Normal` variants, but composing packages
  may still need qualified construction.

## 0.0.2 notes

The 0.0.1 surface is intentionally pre-stability. Planned for 0.0.2:

- A metric source abstraction so a platform adapter can supply real advances
  while the pure estimator remains the deterministic fallback.
- Style tokens for italic/oblique once `gui_theme_engine` grows a style axis.
- Richer line breaking (balanced wrapping, hyphenation policy) behind new
  functions rather than changed semantics of `break_lines`.
- Compatibility changes will be documented here rather than promised as
  stable; `gui_widget_core` 0.0.2's property value names are already consumed
  through its public accessors only.
