# UI Engine visual reference

This browser testbench adapts the supplied Android UI Engine visual reference.
The reference HTML supplies the Material 3 layout and styling; the browser
adapter provides DOM, canvas, and pointer services, while
`lib/browser.nv` owns the interactive controls and state updates as Noctivue
WASM.

Build the browser module from the repository root:

```powershell
cargo run -p noct-cli -- build examples\ui_engine_reference\lib\browser.nv --backend wasm --emit-wasm=target\ui-engine-reference.wasm
python -m http.server 8000
```

Open <http://localhost:8000/examples/ui_engine_reference/web/>. The reference
includes layout and density controls, Material 3 widgets and overlays,
typography and token previews, a motion canvas, and pointer telemetry.

Run the browser acceptance test after installing the pinned Playwright
dependencies:

```powershell
npm ci --prefix examples\wasm_ui_demo
cargo test -p noct-cli --test wasm_browser_demo ui_engine_reference_testbench_runs_in_browser -- --ignored --exact
```
