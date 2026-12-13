# gui_labels

Static and state-bound text labels with accessible naming and typography
requests for the Noctivue GUI feature libraries.

A `Label` is plain data: displayed text, an optional binding key, a typography
style role, and an optional explicit accessible name. Nothing here assumes a
renderer. The package produces values, a renderer-neutral accessibility node,
and a typography request. Version `0.0.1` is the first release; the public
surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports five namespaces:

| Namespace | What it provides |
| --- | --- |
| `label` | `Label`: `static_label`, `bound_label`, `with_text`, `bind`, `with_style_role`, `with_accessible_name`, `effective_name`, `is_empty`, `describe` |
| `style_role` | `default_style_role`, `all_style_roles`, `check`, `style_role_valid`, `style_role_error` |
| `font_request` | `to_font_request` |
| `accessible` | `to_accessible_node` |
| `validation` | `validate` |

`Label` fields are public: `text`, `bound_key`, `bound`, `style_role`,
`accessible_name`, and `has_explicit_name`.

## Example

```noctivue
import accessible
import font_request
import gui_accessibility_tree::node
import gui_theme_engine::theme
import gui_typography::font
import gui_widget_core::identity
import label

fn expect_label(value: Result<label::Label, String>) -> label::Label:
    match value:
        Ok(entry): entry
        Err(e): panic("expected label: {e}")

fn expect_node(value: Result<node::AccessibleNode, String>) -> node::AccessibleNode:
    match value:
        Ok(entry): entry
        Err(e): panic("expected node: {e}")

fn expect_request(value: Result<font::FontRequest, String>) -> font::FontRequest:
    match value:
        Ok(request): request
        Err(e): panic("expected request: {e}")

fn main():
    let title = expect_label(label::with_style_role(label::static_label("Noctivue"), "title"))
    let status = label::bind(label::bound_label("status.text"), "Ready")
    let id = identity::root_id()
    let entry = expect_node(accessible::to_accessible_node(status, id))
    let light = theme::light_theme()
    let request = expect_request(font_request::to_font_request(title, light))
    println(label::describe(title))
    println(label::describe(status))
    println(node::accessible_name(entry))
    println(font::describe_request(request))
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
label(static, role=title, text=Noctivue)
label(bound, role=body, key=status.text, text=Ready)
effective status name: Ready
accessible node: Ready (static-text)
title font: system-ui upright 600 22
```

## Direct dependencies

- `gui_widget_core =0.0.2` (registry) for `identity::WidgetId`.
- `gui_typography =0.0.1` (registry) for `font::FontRequest`, the theme
  adapter, and typography role naming.
- `gui_accessibility_tree =0.0.2` (registry) for `node::AccessibleNode` and
  `role::AccessibleRole`.

All three are exact registry versions; there is no `path:` or `git:` source.
Tier is native.

`to_font_request` takes a `gui_theme_engine::theme::Theme` because that is the
type `gui_typography`'s theme adapter accepts. `gui_theme_engine` is resolved
through `gui_typography`'s locked dependency closure; it is not a declared
direct dependency of this package.

## Error and ownership behavior

- Every value is immutable data. Constructors and edits return new labels;
  nothing is global or implicitly shared, and two labels can coexist in one
  process.
- `with_style_role` returns `Result<Label, String>` and rejects a role the
  default typography scale does not know, naming the role. It never clamps or
  silently substitutes `body`.
- `with_accessible_name(label, "")` clears the explicit name, so
  `effective_name` falls back to the text.
- `bind` updates the text and keeps the binding key and bound flag. Binding a
  static label only changes its text; it does not create a key.
- `to_accessible_node` returns `Err("label has no accessible name")` for a
  label with neither text nor an explicit name, instead of emitting an unnamed
  static-text node. A successful node has role `static-text`, the effective
  name, the text as value, and default (non-focusable) states.
- `to_font_request` surfaces the theme engine's missing-token error for a role
  the theme does not define; there is no silent fallback.
- `validate` checks in a fixed order: a bound label needs a non-empty key, an
  explicit name must be non-empty, the style role must be known, and something
  must be displayable or announceable. It returns the label unchanged.

## Tests

    noct test

Five suites cover the label model and descriptions, typography role
acceptance and rejection, accessibility projection, theme font requests, and
validation invariants.

## Limitations (0.0.1)

- Text is a single plain string: no rich text runs, markup, or inline styles.
- There is no reactive subscription. A state-bound label is updated by its
  owner calling `bind`; the package does not observe a store.
- There is no wrapping, ellipsis, truncation, or measurement here. Those are
  `gui_typography`'s `line_break` and `metrics` modules.
- `with_style_role` validates against the default theme's five text roles
  (`caption`, `body`, `subtitle`, `title`, `display`). A custom theme role is
  rejected even if that theme defines tokens for it; assign the public field
  directly only if you accept that `validate` will still reject it.
- The accessibility node is static text only: not focusable, with no live
  region, selection, or link semantics.
- No renderer is included: drawing, layout, hit testing, and text selection are
  out of scope. A native adapter decides how the data is presented.
- Compatibility changes for `0.0.2` will be documented here rather than
  promised as stable.
