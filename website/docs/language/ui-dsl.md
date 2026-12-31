---
title: UI DSL
description: The approved typed UI declarations and component contract for Noctivue.
sidebar_position: 17
---

# UI DSL

The UI DSL is a typed provider layer, not a set of globally reserved widget
keywords. Import `@ui` in each file that declares a model, pulse, surface, or
bind, or uses a UI component.

```nv
// CLI execution remains gated by E0210 until a render host is connected.
import @ui

model Counter:
    value: 0

pulse doubled(counter: Counter) -> Int:
    counter.value * 2

surface CounterView(counter: Counter):
    column(gap: Space.Large):
        text(value: "Value: {counter.value}")
        button(label: "Add"):
            on tap [&mut counter](_event):
                counter.value: counter.value + 1

bind CounterView(Counter):
    window(title: "Counter")
```

The compiler parses and type-checks provider declarations, including
component properties, children, event payloads, and captures. The formatter,
language server, and editor understand these forms. Unbound `surface`
definitions can be checked as declarative library content, but are not emitted
as runtime values. **A `bind` has no connected render host yet:** a file with
a `bind` fails closed with E0210 rather than building or running a
no-op UI. The interpreter can evaluate a bind into a host-neutral tree and
dispatch staged model events for runtime tests, but that path is not yet
connected to the CLI or a renderer. Examples on this page document the
approved API contract; they are not yet runnable UI applications.

## Declaration roles

| Form | Purpose |
|---|---|
| `model` | Owned mutable UI state, scoped to the bound surface's lifetime |
| `pulse` | Pure derived data with tracked model dependencies |
| `surface` | Typed component tree for its inputs |
| `bind` | Attaches one root surface and one model instance to one window |

A `bind` contains exactly one `window(title: String, width: Float?, height:
Float?)`. It may select a theme with `theme:`; otherwise it uses
`Theme.Noctivue`.

## Built-in components

Properties are named, statically typed, and closed: unknown, duplicate, or
wrongly typed properties are diagnostics. Lengths are logical-pixel `Float`
values. Optional properties are marked `?`.

| Components | Properties | Children / events |
|---|---|---|
| `column`, `row` | `gap: Space?`, `padding: Space?` | Many children |
| `grid` | `columns: Int`, `gap: Space?` | Many children |
| `stack` | None | Many children |
| `scroll` | None | One child |
| `lazy_column` | `gap: Space?` | Keyed row builder |
| `card` | `padding: Space?` | Many children |
| `spacer` | `size: Float?` | No children |
| `positioned` | `x: Float`, `y: Float` | One child; direct child of `stack` |
| `canvas` | `width: Float`, `height: Float`, `label: String` | `tap`, `pointer_move` |
| `text`, `paragraph` | `value: String` (`text` also has `tone: Tone?`) | No children |
| `heading` | `value: String`, `level: Int?` | No children |
| `icon` | `name: IconName`, `label: String?` | No children |
| `image` | `source: AssetRef`, `alt: String`, `width: Float?`, `height: Float?` | No children |
| `divider` | None | No children |
| `progress` | `value: Float?`, `label: String?` | No children |
| `button` | `label: String`, `enabled: Bool?` | `tap`, `focus_change` |
| `text_field` | `value: String`, `label: String`, `enabled: Bool?`, `placeholder: String?` | `change`, `submit`, `focus_change` |
| `text_area` | `value: String`, `label: String`, `enabled: Bool?`, `rows: Int?`, `placeholder: String?` | `change`, `focus_change` |
| `check_box`, `switch` | `checked: Bool`, `label: String`, `enabled: Bool?` | `change`, `focus_change` |
| `radio_button` | `selected: Bool`, `label: String`, `enabled: Bool?` | `change` (true only), `focus_change` |
| `slider` | `value: Float`, `min: Float`, `max: Float`, `label: String`, `step: Float?`, `enabled: Bool?` | `change`, `focus_change` |
| `select` | `value: String`, `options: List[Choice]`, `label: String`, `enabled: Bool?` | `change`, `focus_change` |
| `dialog` | `open: Bool`, `title: String` | Many children; `change` (false only) |

`Choice` has `id: String` and `label: String`; IDs must be unique. Interactive
components require accessible labels. Icon and image string literals are
validated as `IconName` and project-relative `AssetRef` values; absolute paths
and parent traversal are invalid. Dynamic icon names and asset paths, plus
dynamic `Choice` IDs, are checked while building the host-neutral tree. An
invalid value rejects the mount or event update before the new model/tree
version is published. Advanced controls remain reusable package surfaces
rather than built-in syntax.

## Rows and event handlers

`lazy_column` accepts a keyed row builder. Keys are stable `Int` or `String`
values and unique within that list.

```nv
// CLI execution remains gated by E0210 until a render host is connected.
lazy_column:
    for item in items key item.id:
        text(value: item.name)
```

Nested `on` blocks support only events exposed by that component. Handlers
declare captures explicitly: `&mut model` for transactional model writes, or
`copy expression as local` for a copied `Copy` value. A component accepts at
most one handler per event at a call site.

The interpreter runtime foundation serializes event dispatch, stages mutable
model captures, rolls them back on handler failure, and rebuilds keyed row
captures after commit. A connected render host and dependency-tracked,
incremental pulse recomputation remain outstanding, so E0210 stays enabled.

For the complete provider and lifecycle contract, see the
[`trial/noctivue_ui_dsl_spec.md`](https://github.com/visionarysoftworks-sys/noctivue/blob/language-redesign-implementation-20261229/trial/noctivue_ui_dsl_spec.md)
design baseline.
