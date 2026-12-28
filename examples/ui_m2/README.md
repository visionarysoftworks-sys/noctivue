# UI-M2 examples

The Windows entry point is `lib/main.nv`. The browser dashboard is
`lib/browser.nv`; its widget text and metric values are authored in Noctivue
and mapped to semantic HTML by `web/host.mjs`. `stdlib/gui/web.nv` provides the
role-to-element contract (native HTML semantics where available, ARIA roles
where needed); the host validates element, role, and input-type names before
creating DOM nodes. The browser example exercises native button and checkbox
mappings, explicit accessible names, visible checkbox label association, and
initial checked-state rendering. DOM button clicks and checkbox changes are
translated through the existing `GuiEvent` decoder; the Playwright test verifies
Enter and Space keyboard activation, checkbox toggling, and delivery of
`ControlActivated` and `ControlValueChanged` events to Noctivue. The checkbox's
current checked value is decoded, applied to the Noctivue widget state, and
serialized back to the DOM host. Its value is persisted in browser-local
storage and restored into widget state when the dashboard starts. This
persistence is local to the browser profile and is not synchronized across
devices.
The page follows the system light/dark preference, and browser acceptance checks
minimum 4.5:1 contrast for primary text, metric detail text, and button labels
in both schemes.

Build the browser module from the repository root:

```powershell
cargo run -p noct-cli -- build examples\ui_m2\lib\browser.nv --backend wasm --emit-wasm=target\ui-m2-browser.wasm
node examples\ui_m2\web\package-static.mjs target\ui-m2-browser.wasm target\ui-m2-static
python -m http.server 8000 --directory target\ui-m2-static
```

Open <http://localhost:8000/examples/ui_m2/web/> to run the packaged static
output. To run directly from the repository, use `python -m http.server 8000`
and open the same path. The Playwright acceptance test is ignored by default
because it needs Chromium and the pinned npm dependencies installed for
`examples/wasm_ui_demo`.

The acceptance test also verifies that a browser reload after rebuilding the
WASM bundle renders the rebuilt application.

```powershell
npm ci --prefix examples/wasm_ui_demo
cargo test -p noct-cli --test wasm_browser_demo ui_m2_browser_dashboard_renders_accessible_controls_and_supports_keyboard_events -- --ignored --exact
```

This is an incremental DOM-target milestone, not yet the complete managed
`libs/ui` adapter, full widget-tree renderer/design-token CSS, or a WCAG 2.2 AA
certification.

## Android portrait preview

The Android entry point uses the single-import `@ui` facade and a portrait
dashboard layout sized for a 400-by-875 logical-pixel phone viewport. Build and
install it on a connected Android device; no emulator is required:

```powershell
cargo run -p noct-cli -- build examples\ui_m2\lib\android.nv --android -o target\ui-m2-android.apk
adb install -r target\ui-m2-android.apk
adb shell am start -n org.noctivue.app/android.app.NativeActivity
```
