# gui_theme_engine

Color, spacing, typography, and state design tokens with deterministic theme
lookup and overrides for the Noctivue GUI feature libraries. It is deliberately
**renderer-free**: no drawing, window handles, or native widgets live here.

Version `0.0.1` is the foundation. The public surface is pre-stability.

## Public surface

The root module exposes eight namespaces:

| Namespace | What it provides |
| --- | --- |
| `color` | `Color` (RGBA) with validated 8-bit channels: `rgb`, `rgba`, `with_alpha`, `channel_valid`, `color_eq`, `mix`, `to_hex`, `from_hex` |
| `tokens` | `Token`, `TokenValue`, `TokenSet`, and an ordered bag: `append`, `merge`, `find`, `lookup`, `has`, typed accessors, `token_eq`, `describe_token` |
| `palette` | `Palette` and the `light_palette` / `dark_palette` constants: `palette_named`, `palette_names`, `palette_tokens` |
| `spacing` | `SpacingScale`: `default_spacing`, `spacing_steps`, `spacing_named`, `validate_spacing`, `spacing_tokens` |
| `typography` | `TypeStyle`, `TypographyScale`: `default_typography`, `type_style`, `typography_styles`, `typography_sizes`, `typography_style`, `validate_typography`, `typography_tokens` |
| `state` | `InteractionState` (`Normal`, `Hovered`, `Pressed`, `Disabled`, `Focused`), `StateLayer`: `state_name`, `state_suffix`, `state_token_name`, `all_states`, `layer_color`, `layer_tokens` |
| `theme` | `Theme`, `ThemeMode`: `light_theme`, `dark_theme`, `mode_name`, `with_override`, `with_overrides`, `renamed`, `find_token`, `theme_token_count` |
| `resolve` | Typed lookup over a theme: `resolve`, `resolve_color`, `resolve_length`, `resolve_number`, `resolve_text`, `resolve_state`, `resolve_state_color`, `resolve_with` |

## Token names

Tokens are plain strings in one flat namespace:

- `color.<name>` for palette colors (`color.accent`), plus
  `color.<name>.<state>` for the four non-normal interaction states.
- `spacing.<step>` (`spacing.xs` .. `spacing.xxl`).
- `typography.<role>.<property>` (`typography.body.size`, `.weight`,
  `.line-height`, `.family`).

`InteractionState.Normal` is the base token itself; `Hovered`, `Pressed`,
`Disabled`, and `Focused` append `.hovered`, `.pressed`, `.disabled`, and
`.focused`. `resolve_state` falls back to the base token when a state-specific
token is not defined, so a theme may style only the states it cares about.

## Minimal example

```noctivue
import color
import resolve
import theme

shift main():
    let light: theme::light_theme()
    route resolve::resolve_color(light, "color.accent"):
        Result.Ok(value: accent):
            let hex: color::to_hex(accent)
            println("accent: {hex}")
        Result.Err(error: e): println("missing: {e}")
```

`examples/minimal.nv` uses `derive`/`shift`, typed declarations,
qualified state variants, and `route` with named payloads:

    noct run examples/minimal.nv

## Tests

    noct test

## Direct dependencies

None. The package uses only core language features, so it can be published and
consumed without any other registry package. It does not depend on
`gui_widget_core` in 0.0.1; themes are plain data that a widget or renderer can
read.

## Error and ownership behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared. Two themes can coexist in one process.
- `Color` constructors return `Result[Color, String]` instead of clamping, so an
  out-of-range channel is an error that names the channel and value. `mix` is
  the documented exception: it clamps the percentage and stays in range.
- Token lookup is last-wins over an ordered list. Missing tokens are errors:
  `theme token \`name\` is not defined` or
  `theme \`light\` has no token \`name\``. Typed lookups add
  `token \`name\` is a length, not a color`.
- Built-in palettes are constants; an invalid built-in channel is a programming
  error and panics. User colors go through `color::rgb` / `color::rgba`.
- Overrides are appended, never mutated in place: `with_override` and
  `with_overrides` return a new `Theme`, and the original keeps its values.

## Limitations (0.0.1)

- No renderer integration: the package never draws and makes no pixel claims.
- No serialization format for themes yet; tokens are in-memory values.
- No selector matching or stylesheet cascade. `gui_style_sheets` owns that; this
  package only resolves named tokens and state fallbacks.
- Deriving state colors from a palette is a fixed convex blend (see
  `theme::layer_for`), not a perceptual color model. Hand-authored layers can
  replace it through overrides.
- Font families are strings; no font loading or metrics live here.

## Roadmap to 0.0.2

- Optional `gui_widget_core` integration: resolve `StyleToken` properties
  directly from a `TokenSet`.
- A stable serialized theme document with forward-compatible token names.
- More state axes (selected, checked, invalid) once the widget state contract
  grows them.
- Perceptual color operations (contrast ratio, OKLCH) if consumers need
  accessible palette generation.
