# UI-M2 examples

The Windows entry point is `lib/main.nv`. The browser dashboard is
`lib/browser.nv`; its widget text and metric values are authored in Noctivue
and mapped to semantic HTML by `web/host.mjs`.

Build the browser module from the repository root:

```powershell
cargo run -p noct-cli -- build examples\ui_m2\lib\browser.nv --backend wasm --emit-wasm=target\ui-m2-browser.wasm
python -m http.server 8000
```

Open <http://localhost:8000/examples/ui_m2/web/>. The Playwright acceptance
test is ignored by default because it needs Chromium and the pinned npm
dependencies installed for `examples/wasm_ui_demo`:

```powershell
npm ci --prefix examples/wasm_ui_demo
cargo test -p noct-cli --test wasm_browser_demo ui_m2_browser_dashboard_renders_and_supports_keyboard_refresh -- --ignored --exact
```

This is a browser-host proof of concept, not yet the complete managed `libs/ui`
adapter or a WCAG 2.2 AA certification.

## Android portrait preview

The Android entry point uses the single-import `@ui` facade and a portrait
dashboard layout sized for a 400-by-875 logical-pixel phone viewport. Build and
install it on a connected Android device; no emulator is required:

```powershell
cargo run -p noct-cli -- build examples\ui_m2\lib\android.nv --target aarch64-linux-android -o target\ui-m2-android.apk
adb install -r target\ui-m2-android.apk
adb shell am start -n org.noctivue.app/android.app.NativeActivity
```
