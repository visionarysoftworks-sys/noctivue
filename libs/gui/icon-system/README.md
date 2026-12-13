# gui_icon_system

Named icon identifiers, validated size/tint requests, a deterministic icon
catalog, and abstract glyph/command/asset resolution for the Noctivue GUI
feature libraries. It is deliberately **renderer-free**: an icon resolution is
plain data, and the renderer chooses the actual representation.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports seven namespaces:

| Namespace | What it provides |
| --- | --- |
| `names` | `IconId` and strict name validation: `max_name_length`, `validate_name`, `icon_id`, `icon_name`, `icon_eq` |
| `optical` | `OpticalAlignment` metadata: `centered`, `optical_alignment`, `optical_eq`, `combine`, `describe` |
| `registry` | `IconSource` (`Glyph` / `Command` / `Asset`), `IconDefinition`, `IconRegistry`: `icon_definition`, `source_kind`, `source_value`, `describe_source`, `source_eq`, `empty_registry`, `icon_count`, `find`, `lookup`, `has`, `register`, `registry_names` |
| `catalog` | `IconCatalog` sorted by name: `catalog_from_registry`, `catalog_count`, `catalog_names`, `catalog_find`, `catalog_lookup`, `catalog_has` |
| `request` | `IconTint` (`TokenTint` / `ColorTint`), `IconRequest`: `validate_size`, `token_tint`, `color_tint`, `tint_token`, `tint_color`, `tint_style_token`, `describe_tint`, `tint_eq`, `icon_request`, `icon_request_aligned`, `with_size`, `with_tint`, `with_optical` |
| `resolve` | `IconResolution`: `resolve_tint`, `resolve_icon`, `resolve_source`, `resolve_request`, `describe_resolution` |
| `widgets` | Widget property projection through `gui_widget_core`: `request_properties`, `request_icon_name`, `request_tint_token` |

## Imports

```noctivue
import gui_icon_system::catalog
import gui_icon_system::names
import gui_icon_system::optical
import gui_icon_system::registry
import gui_icon_system::request
import gui_icon_system::resolve
import gui_theme_engine::theme
```

The `widgets` namespace additionally needs `gui_widget_core`.

## Minimal example

```noctivue
fn expect_id(name: String) -> names::IconId:
    match names::icon_id(name):
        Ok(value): value
        Err(e): panic("bad name: {e}")

fn add_icon(icons: registry::IconRegistry, name: String, source: registry::IconSource) -> registry::IconRegistry:
    let id = expect_id(name)
    let alignment = optical::centered()
    let definition = registry::icon_definition(id, source, alignment)
    match registry::register(icons, definition):
        Ok(updated): updated
        Err(e): panic("duplicate: {e}")
```

`examples/minimal.nv` is a complete, compiling example. Run it from the
package root:

```text
noct run examples/minimal.nv
```

Its output:

```text
catalog: 3 icons
  check
  menu
  star
resolved: star size=20 tint=#286edc source=glyph:★ optical=0,1
explicit: star size=16 tint=#ff0000 source=glyph:★ optical=0,0
unknown icon: unknown icon `missing`
missing tint: theme `light` has no token `color.missing`
```

## Tests

```text
noct test
```

Six focused suites cover name validation, duplicate registration, unknown
names, invalid sizes, tint resolution, deterministic catalog order, and the
widget property projection.

## Direct dependencies

| Package | Version | Tier | Used for |
| --- | --- | --- | --- |
| `gui_widget_core` | `=0.0.2` | native | widget property projection (`widgets`) |
| `gui_theme_engine` | `=0.0.1` | native | tint token resolution (`resolve`) |

No `path:` or `git:` dependencies.

## Error and ownership behavior

- Every value is immutable plain data. `register` returns a new registry; the
  original is unchanged, and two registries can coexist.
- Icon names are validated once, at construction: non-empty, at most 64
  characters, starting with a lowercase letter, and only lowercase letters,
  digits, and single `.`/`-`/`_` separators. Invalid names never become an
  `IconId` through `icon_id`.
- Duplicate registration fails with ``duplicate icon `name` `` and does not
  modify the registry.
- Lookup of an unregistered name fails with ``unknown icon `name` ``.
- Request sizes must be positive: `icon size must be greater than 0, got N`.
- A tint token name must not be empty. Token tints resolve through the theme
  engine, so a missing token is ``theme `light` has no token `name` `` and a
  non-color token is ``token `name` is a length, not a color``. Explicit color
  tints never consult a theme.
- `resolve_request` checks in a fixed order: the icon first, then the tint.
  The first failure is returned.
- Optical offsets are additive metadata: the icon's designed alignment plus
  the request's per-use nudge. Nothing is clamped.

## Limitations (0.0.1)

- **No drawing.** The package never renders, measures glyphs, loads fonts, or
  produces pixels. `Glyph`, `Command`, and `Asset` are abstract identifiers
  that a renderer interprets.
- No asset loading or file I/O; `Asset("icons/star")` is only an id.
- No icon aliases, fallback chains, or state-specific icon variants.
- Optical alignment is metadata only; the renderer decides whether to apply
  it.
- Names are ASCII-only by design.
- The widget projection is one-way: properties are output, not parsed back
  into a request.

## Notes for 0.0.2

- Icon sets, aliases, and deterministic fallback when a name is missing.
- State-aware tint resolution (hovered/pressed/disabled) via
  `gui_theme_engine::resolve_state_color`.
- Optional integration with the native GUI asset catalog (`stdlib/gui/assets`)
  for asset-id validation.
- Serialization for catalogs and resolutions.
- Renderer adapters stay outside this package.
