# Noctivue Native UI Engine: Implementation Backlog

Status: Ordered backlog, 2026-12-28

This backlog implements `trial/native_ui_engine_design.md` using the accepted
choices recorded there. It is intentionally ordered from feasibility and
contracts through platform implementation and release acceptance. It is not
permission to access a phone; Android device testing remains opt-in.

## Accepted constraints

* Platform order: Windows and Linux first, web next, Android after web, then
  iOS after Mac/Xcode validation is available.
* Windows controls: Win32. Linux controls: GTK 4.
* Native controls and custom Skia content may mix arbitrarily in the first
  prototype. Mixed composition must use one state/geometry/semantics
  snapshot, preserve z-order, and report unsupported operations explicitly.
* Native text uses the native platform text system; custom-scene text uses
  Skia shaping/layout. Caches are backend-specific.
* ABI v2 uses versioned typed C records submitted in batches.
* Native targets must not use a WebView/browser shell. The browser DOM is
  reserved for the actual web target.
* Keep the current engine as the working default while the new engine is
  built separately. Use the explicit `--ui-engine new` selector to opt in;
  without it, preserve current behavior. Never silently fall back between
  engines or change the default without user approval.
* Keep existing UI, scroll, animation, accessibility, and Skia work when it
  satisfies the new contracts. Do not start by replacing Skia.

## Completion definition

The engine is complete when:

1. A versioned frame transaction produces a consistent component tree,
   geometry, native operations, display list, hit-test data, and semantics.
2. The current engine remains the default and passes its existing regression
   suite; the new engine is isolated and selectable with `--ui-engine new`.
3. Win32 and GTK 4 both demonstrate native controls mixed with custom content
   under tested ordering, input, clipping, transforms, focus, and accessibility
   behavior.
4. The web target uses semantic DOM and is packaged separately from native
   targets. `noct run --web` serves a development app and `noct build --web`
   preserves legacy behavior by default and supports the new engine only with
   explicit opt-in.
5. Android implements the same contracts after web; iOS follows only when
   Mac/Xcode validation is available.
6. Frame/startup/resource evidence is available, release artifacts pass the
   no-browser audit, and every supported backend reports failure/fallback
   instead of a false-success result.

## Critical path

```text
Decision record
    -> parallel-engine boundary and explicit selector
    -> Win32/GTK mixed-composition feasibility spikes
    -> benchmark and trace contract
    -> frame scheduler + typed ABI v2
    -> immutable state/reconciliation + layout/semantics
    -> Win32 mixed backend
    -> GTK 4 mixed backend
    -> web DOM + CLI bundle/dev server
    -> Android native adapter
    -> iOS adapter (Mac/Xcode prerequisite)
    -> cross-platform release gate
```

The feasibility spikes happen before locking the production ABI because
native-view/GPU-surface composition is the highest architectural risk. The
ongoing `skia-gpu-surfaces` task is a dependency for production mixed-renderer
work; reuse its implementation and tests rather than creating a parallel
surface subsystem. Establish the new-engine boundary/selector before adding
new runtime implementation. The first Win32 feasibility check may use the
current CPU path to establish native/control z-order and input behavior;
GPU-specific composition and performance remain gated on `skia-gpu-surfaces`.

## Phase 0: Preserve the working engine and prove composition

### 0.0 Parallel-engine boundary and selector

Keep the current engine code path intact and default. Add the public
`--ui-engine new` selector to `noct run` and `noct build`; `--web` remains the
independent platform target. Develop the new engine in a separate module
boundary, and use a compile-time Cargo feature only if needed to keep it out
of default binaries.

The legacy path must continue to work without changes to its CLI inputs,
outputs, artifacts, or runtime behavior. If the new path is not available for
a selected target, fail with a clear message instead of silently choosing the
legacy engine. Preserve the legacy path until the user approves migration
after parity and regression acceptance.

Record and regression-test the current web integration as part of this
boundary:

* The `.nv` app builds a retained widget tree; the shared `gui::web` adapter
  resolves layout and maps widgets to semantic DOM/ARIA elements.
* The Noctivue-owned JS host forwards browser events into Wasm. On resize it
  calls the optional `browser_resize` export, rebuilds the DOM, and preserves
  input values, checked/selected state, focus, and text selection.
* `noct run --web` stages the page, CSS, JS entry, and host; it serves on
  loopback by default and exposes the server to the LAN only with `--lan`.
  The current example is available at `http://127.0.0.1:4317/`.

**Exit:** default invocations still use the current engine and pass existing
regressions. `--ui-engine new` selects only the new implementation, and an
unavailable new-engine target returns an explicit error. The web behavior
above is covered as a preserved baseline.

### 0.1 Win32 composition spike

Use the existing Windows host to show one Win32 native control and one Skia
custom node in one parent. Exercise each in front of and behind the other,
resize/DPI changes, rectangular clipping, a transform, pointer targeting,
keyboard focus, and UI Automation visibility.

**Existing-code audit:** `gui_windows.rs` paints Skia into the parent
`WM_PAINT` HDC and creates native buttons/text inputs as child HWNDs. This
only demonstrates custom content behind controls. Test DirectComposition
targets both above and below child windows, then test a custom child surface
as a sibling interleaved with native controls. Do not treat either DComp
target layer or a successful GPU swap as proof of arbitrary ordering.

**Win32 child-surface evidence (2026-12-29):** the ignored, opt-in test
`runtime-native/src/ui_engine_win32_composition_spike.rs` creates two native
buttons and a separate `CS_OWNDC` child HWND backed by its own WGL/Skia
surface. On this Windows host, the test passed with `--features skia-gl`:
`SetWindowPos` produced custom-over-native, native-over-custom, and
native/custom/native sibling orders; child hit testing followed sibling
z-order; a native button received keyboard focus. A rectangular window region
clipped the custom surface and redirected hit testing through the clipped
area to the native button. Resizing the child HWND and WGL surface also
rendered successfully at the new dimensions. `PrintWindow` captured the
ordering, clipped, and resized arrangements:
`%TEMP%\noctivue-win32-custom-over-native.bmp`,
`%TEMP%\noctivue-win32-native-over-custom.bmp`,
`%TEMP%\noctivue-win32-native-custom-native.bmp`,
`%TEMP%\noctivue-win32-clipped-surface.bmp`, and
`%TEMP%\noctivue-win32-resized-surface.bmp`.

This proves one viable HWND/WGL sibling-interleaving path, not the full
composition contract. A live UI Automation client exposed the parent as a
Window and the custom and two native-button HWNDs as Pane elements. The spike
does not attach the production AccessKit adapter, and this result does not
prove the expected Button semantics or mixed-tree accessibility. The current
Skia operation set has no transform operation; DPI changes, DirectComposition
target layers, production resource/performance costs, and multiple custom
islands also remain untested. GTK 4 cannot be exercised in this environment:
no WSL distribution or GTK 4 runtime is installed. Each custom island in the
spike owns an additional HWND and GPU context, with creation/rendering/
destruction on the UI thread. Keep this task open; resolve these gaps before
selecting this structure for production. To repeat the live UIA inspection,
set `NOCT_UI_ENGINE_UIA_PROBE_SECS` to the number of seconds to keep the
test windows open while querying them.

**Gate resolution update (2026-12-29):** the Win32 proof now enables
per-monitor DPI awareness and verified the live parent at 144 DPI (1.50x).
The custom surface is scaled with the reported DPI, clipped and resized with
its HWND, and all z-order/input checks pass. The test also establishes the
capability boundary: native HWND islands are axis-aligned; arbitrary native
control transforms are not a supported Win32 promise. The retained UIA tree
unit test passes with `--features a11y`, but mixed native/custom provider
ownership was not proven in the isolated spike. DirectComposition is not
selected by this gate because the sibling-HWND path supplies tested z-order
and no DirectComposition binding is available in `windows-sys 0.61.2`.
Multiple custom islands and production resource/performance measurements
remain separate performance work. GitHub Actions provides the GTK 4 host via
an Ubuntu runner, so local WSL installation is not required; the first
headless GTK4/AT-SPI run is being added as an opt-in CI spike.

**Exit:** record which operations work, their thread/lifetime requirements,
the minimum surface/window structure required for arbitrary ordering, and any
HWND/surface ordering constraints. Capture a test screenshot and a short
trace. If the required interleaving cannot be demonstrated with an acceptable
resource/thread model, stop before production integration and return the
specific tradeoff for resolution. Do not generalize from a successful
`BeginPaint` or GPU build.

### 0.2 GTK 4 composition spike

Create a GTK 4 host with a native control and one custom-rendered node in a
shared scene. Determine GTK/GLib event-loop ownership and how the existing
window/render path can integrate without nested-loop deadlocks. Exercise
ordering, clipping, transforms, input, focus, and AT-SPI.

**Linux runner implementation:** `runtime-native/src/ui_engine_gtk4_composition_spike.rs`
is compiled only for Linux tests with the opt-in `gtk4-spike` feature. A
`GtkFixed` scene places a semantic GTK button over a `GtkDrawingArea`; the
drawing callback renders a retained Skia display list to a CPU raster and
hands the pixels to GTK's Cairo drawing context. The spike changes sibling
order, checks GTK hit-testing and focus, exercises clipping, resize, and a
GSK child transform, and leaves GTK/GLib in sole ownership of the event loop.
`.github/workflows/ci.yml` installs GTK4, Skia, Xvfb, DBus, and AT-SPI on
`ubuntu-latest`, runs the probe at `GDK_SCALE=1` and `2`, verifies the live
accessible tree, and uploads a root-window screenshot plus trace.

**Hosted result:** GitHub Actions run
[52486856250](https://github.com/visionarysoftworks-sys/noctivue/actions/runs/52486856250)
passed the GTK4/Skia composition and AT-SPI step at both scale factors. The
probe found the labeled Skia surface and native GTK button in the live
accessibility tree. The uploaded screenshot confirms both render in the shared
scene. This demonstrates the tested sibling ordering, hit-testing, focus,
clipping, resize, and transform behavior under Xvfb.

**Scope limits:** this is a software-raster feasibility test using Cairo to
present Skia CPU pixels, not the production GPU adapter, GPU interop,
arbitrary scene-composition proof, or physical-display performance evidence.
The GTK4 production adapter remains separate work.

**Exit:** the GTK4 composition feasibility gate is passed for the behaviors
above. Do not treat it as production-adapter acceptance or silently replace
native controls with a browser or bitmap.

## Phase 1: Baseline, frame contract, and diagnostics

### 1.1 Define benchmark scenes and release evidence

Create a deterministic app covering a static layout, text, mixed native and
custom content, state changes, scrolling, animation, accessibility, resize,
and multi-window lifecycle. Record environment/build metadata and define how
to capture install size, cold startup, time to first presented frame, peak
memory, frame durations, and missed deadlines.

**Exit:** documented repeatable steps and a baseline format exist for
Windows and Linux. Numeric budgets are deferred until measurements exist.

### 1.2 Specify per-window frame lifecycle

Define states and ordering for request, event drain, state transaction,
reconcile, layout, semantics, paint, native operations, submit, present, and
failure. Distinguish frame callback, renderer submission, and actual
presentation. Add fake-clock/fake-vsync tests for coalescing, in-flight
frames, resize, close, and errors.

**Exit:** each test can identify a frame and prove it is either presented or
failed; idle windows do not continuously redraw.

### 1.3 Add structured tracing and log categories

Add a bounded trace buffer and categories for state, frame, layout, paint,
platform input, surfaces, GPU, and accessibility. Associate events with
session, window, frame, state version, backend, phase, duration, and result.
Measure UI work separately from renderer/presentation work. Do not emit
per-frame tree dumps in normal release operation.

**Exit:** the benchmark can export a trace that identifies the slow frame
phase, active renderer, fallback reason, and present result. Error reporting
preserves the failing phase and does not return success-shaped fallbacks.

## Phase 2: Versioned typed ABI v2

Specify and implement the frame-batch ABI after the composition spike:

* Version/capability negotiation and structure-size fields.
* Stable window/node/frame/state IDs and generation-checked opaque handles.
* Typed arrays for native-control operations, geometry, semantics,
  display-list records, and resource references.
* Explicit error/status enums, thread-affinity rules, and ownership/lifetime
  for every buffer and handle.
* No retained pointers into Noctivue-managed memory after a call returns.
* A compatibility adapter for existing `noctivue_gui_*` entry points until
  all consumers migrate.

**Tests:** C ABI contract test for symbols, layouts, sizes, versions, invalid
values, stale IDs, buffer lifetimes, and error mapping; integration test
submits one frame from Noctivue to the host and receives a result.

## Phase 3: Shared UI state, reconciliation, layout, and semantics

### 3.1 Stable tree identity and atomic state commits

Implement keyed component identity separate from immutable component
descriptions. Preserve state for compatible key/type pairs; dispose removed
nodes after commit. Process each event batch as a transaction and publish a
new state version only after success.

**Tests:** keyed insertion/removal/reorder, replacement, duplicate/stale
events, nested state updates, failed state/build paths, and no backend
observation of partial state.

### 3.2 Phase-aware dirty propagation and layout units

Use explicit dirty phases: reconcile, layout, paint, transform, hit-test,
semantics. Adopt logical `f32` geometry internally and round only at
platform/device boundaries; keep compatibility adapters for integer-facing
APIs. Ensure layout owns final geometry and host controls receive it rather
than running a second unrelated flex policy.

**Tests:** fractional coordinates, scale conversion, constraints, overflow,
clipping, transform invalidation, and unchanged-subtree work counts.

### 3.3 Semantics, text measurement, and resource caches

Derive hit-test and semantics snapshots from the same state version and
geometry as painting. Native controls use native text metrics; custom-scene
text uses Skia shaping/layout. Cache native and Skia measurements separately,
keyed by source/font/style, text, constraints, scale, and backend generation.
Share immutable resources across windows only where ownership is safe.

**Tests:** semantics bounds match hit-test/paint bounds, accessibility IDs
survive compatible updates, font fallback and multiline shaping, cache
invalidation after font/scale/backend changes, and resource release on
window close.

## Phase 4: Win32 production adapter

Build the first complete platform implementation using the existing Win32
window host:

* Map supported Noctivue controls to native Win32 controls.
* Apply batched create/update/remove operations on the correct UI thread.
* Compose HWND/native controls with the Skia custom surface according to the
  Phase 0 capabilities.
* Implement DPI, resize, focus, keyboard/input, event routing, UI
  Automation, and surface/resource teardown.
* Return explicit capability errors where native operations cannot match the
  requested clip/transform/opacity/z-order.

**Exit:** benchmark app exercises mixed composition and state updates. Golden
and geometry checks pass; UI Automation sees the same semantic identities
and actions as Noctivue. GPU and CPU paths are explicit and traceable.

## Phase 5: Linux GTK 4 production adapter

Port the stable frame and ABI contract to GTK 4:

* Own GTK/GLib loop integration without nested loops or blocking redraws.
* Map controls and apply changes on the GTK main context.
* Integrate the Skia surface and native widgets with verified composition.
* Map events, focus, scale, text input, and AT-SPI semantics.
* Ensure closing a window releases its GTK and graphics resources without
  affecting other windows.

**Exit:** the same mixed benchmark and semantics tests pass on Linux. Record
GTK/platform-specific capability differences in the adapter table; no hidden
browser dependency is introduced.

## Phase 6: New-engine web DOM integration and CLI workflow

Add new-engine browser output without replacing the current web path. Reuse
the current `.nv` -> Wasm -> Noctivue host pipeline and shared `gui::web`
adapter where possible; factor shared interfaces rather than duplicating the
JS host or changing legacy output:

* Map controls to semantic HTML elements and ARIA only where native elements
  are insufficient.
* Translate DOM keyboard, pointer, focus, input, and accessibility actions to
  the common event model.
* Preserve style tokens and responsive layout behavior.
* Keep web assets and browser runtime out of Android, Windows, and Linux
  native packages.
* Preserve the current resize behavior: optional `browser_resize` export,
  DOM rebuild, and restoration of field values, checked/selected state, focus,
  and selection. Improve this behavior only with matching regression tests.
* Define bounded Wasm/JS memory ownership; repeated events, resizes, and
  updates must not cause unbounded host-side allocation growth.

Package and serve this browser target through the regular CLI:

* Without `--ui-engine new`, `noct run --web` and `noct build --web` keep
  their current behavior. The new path is explicitly selected with
  `--ui-engine new`; `--web` remains the platform target.
* `noct build --web --ui-engine new` emits a complete static package
  (`index.html`, JS loader/host, Wasm module, styles, declared assets) to a
  documented output directory. Preserve raw `--emit-wasm` as a low-level
  artifact command.
* `noct run --web --ui-engine new` stages the page, CSS, JS entry, host, and
  Wasm module; serves loopback by default; prints the selected URL; and
  supports `--port` plus explicit `--lan`. Preserve legacy launch/server
  behavior; browser auto-launch is not required.
* Add source watching and rebuild/page reload after the initial run/build
  contract is stable. Preserve the last successful bundle when a rebuild
  fails. State-preserving hot reload is a later feature, not a prerequisite
  for the first browser workflow.
* JavaScript is limited to browser integration and Wasm loading; do not
  implement a duplicate language runtime or compiler in JS. Add an alternate
  JS-compiled fallback only after browser-support data justifies it.

**Tests:** browser integration, keyboard-only navigation, screen-reader
semantics, focus, form input, scrolling, resizing, stable focus/selection
across updates, bounded memory over repeated events, full new-engine
`build --web` artifact contents, new-engine `run --web` URL/port/MIME
behavior, explicit LAN binding, legacy web regression behavior with no engine
selector, and artifact/dependency separation.

## Phase 7: Android adapter

Implement after the web milestone, reusing the accepted Java Activity
`ViewGroup` root and typed ABI:

* Dispatch native control mutations on the Android main looper.
* Integrate Choreographer timing and distinguish requested/submitted/presented
  frames.
* Compose Android native controls with the Skia surface and validate
  z-order, clipping, transforms, touch targeting, focus, IME, and virtual
  accessibility nodes.
* Validate suspend/resume, rotation, surface recreation, resource teardown,
  and explicit CPU fallback.

**Exit:** compile/package tests and host tests pass. Physical-device frame,
startup, interaction, and screen-reader validation happens only after the
user makes a device available and authorizes access. No ADB use is implied.

## Phase 8: iOS adapter

Begin only after Mac/Xcode build and test infrastructure is available:

* Host UIKit controls and platform lifecycle through the versioned ABI.
* Implement text, focus, keyboard, accessibility, gestures, and surface
  composition independently from Android.
* Run simulator and physical-device profiling with the same benchmarks.

**Exit:** native/custom composition, semantics, startup, and frame evidence
meet the project release criteria on supported iOS targets.

## Phase 9: Cross-platform hardening and release gate

Run the same behavioral and performance corpus across Win32, GTK 4, web,
Android, and later iOS. Add regression tests for crashes, state identity,
surface loss, event ordering, screen-reader behavior, and app lifecycle.

Release gate requires:

* No native UI path depends on WebView/WebView2/WKWebView/CEF/Chromium.
* Artifact audit distinguishes platform-provided system services from
  browser engines actually packaged or loaded by the app.
* Frame and startup traces report measured stages, refresh rate, build mode,
  device, and backend/fallback state.
* Install size, first-present time, memory, p50/p95/p99 frame times, and
  dropped frames are compared to an agreed measured baseline.
* No UI callback, native-control diff, semantics publication, or renderer
  submit silently fails.

## Backlog index

IDs below match the session task tracker. Dependencies are actual blocking
prerequisites, not just suggested ordering.

| ID | Task | Dependencies | Exit evidence |
| --- | --- | --- | --- |
| `ui-engine-parallel-rollout` | Keep current engine default; add isolated new-engine path and explicit selector | Accepted decisions | Legacy regression baseline; explicit new-engine routing; no silent fallback |
| `ui-engine-composition-spikes` | Prove mixed Win32/Skia and GTK4/Skia composition | Accepted decisions; GPU-specific validation follows Skia GPU work | Capability matrix and overlap/focus/input/semantics demonstrations |
| `ui-engine-benchmark-baseline` | Create deterministic benchmark and measurement protocol | Composition spikes | Repeatable Windows/Linux baseline metadata and trace format |
| `ui-engine-frame-scheduler` | Specify per-window frame transaction and fake-vsync tests | Benchmark baseline; parallel-engine boundary | Deterministic present-or-fail lifecycle |
| `ui-engine-typed-abi` | Implement versioned batched typed C ABI | Frame scheduler | ABI contract and end-to-end frame test |
| `ui-engine-state-reconcile` | Stable IDs, atomic state version, keyed reconciliation | Typed ABI | State and lifecycle regression suite |
| `ui-engine-layout-semantics` | Fractional layout, phase invalidation, semantics and text cache | State reconcile | Geometry/semantics/text/cache tests |
| `ui-engine-win32-adapter` | Production Win32 native/custom host | Layout/semantics; composition spikes; existing Skia GPU work | Mixed benchmark, UIA, DPI and lifecycle validation |
| `ui-engine-gtk4-adapter` | Production GTK4 native/custom host | Win32 adapter; layout/semantics; composition spikes | Mixed benchmark, AT-SPI and event-loop validation |
| `ui-engine-web-dom` | New-engine semantic DOM integration | GTK4 adapter; parallel-engine boundary; shared state/semantics; preserve current `gui::web` behavior | Browser semantics and legacy compatibility tests |
| `ui-engine-web-workflow` | Add opt-in `--ui-engine new` web run/build lifecycle | Parallel-engine boundary; web DOM; shared state/semantics | Legacy default unchanged; new-engine server flow and full static bundle |
| `ui-engine-android-adapter` | Android Activity/JNI mixed renderer | Web workflow; typed ABI; shared state/semantics | Package tests plus authorized live-device evidence |
| `ui-engine-ios-adapter` | UIKit mixed renderer | Android adapter; Mac/Xcode availability | iOS simulator/device tests |
| `ui-engine-release-gate` | Cross-platform correctness/performance/no-browser release gate | All supported adapters, including web workflow | Comparable traces, artifact audit, release acceptance |

No calendar estimates are assigned before the composition spike and baseline
show the actual platform and performance costs.
