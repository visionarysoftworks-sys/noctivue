# `@ui`

`libs/ui` is the user-facing facade over `stdlib/gui`; it contains no
independent widget, state, or renderer implementation. Import the package
once and keep related APIs discoverable under namespaces:

```noctivue
import @ui

fn dashboard() -> [ui::widget::Widget]:
    [
        ui.text(ui.canvas.rect(24, 20, 320, 32), "Operations dashboard"),
        ui.button(ui.canvas.rect(24, 64, 160, 40), "Refresh"),
    ]

fn launch(widgets: [ui::widget::Widget]) -> Result<Bool, String>:
    ui.run("Northstar", 800, 600, widgets, ui.canvas.rgb(24, 28, 36))
```

The facade also provides `ui.text`, `ui.button`, `ui.run`, and
`ui.run_with_handler` shortcuts. The complete GUI modules remain available
through `ui.widget`, `ui.application`, `ui.canvas`, `ui.layout`,
`ui.retained`, `ui.controls`, `ui.events`, `ui.assets`, `ui.fonts`,
`ui.images`, and the other exported namespaces.

Use the module namespaces for APIs with overlapping names, such as
`ui.images.acquire(...)` and `ui.fonts.acquire(...)`. Type paths preserve the
same shape, for example `ui::widget::Widget`.

The facade follows the support boundaries in
[`../../stdlib/gui/README.md`](../../stdlib/gui/README.md). Windows is the
implemented native adapter; browser/Android adapters, live DPI/IME acceptance,
and several catalog-specific control visuals/interactions are still in
development.
