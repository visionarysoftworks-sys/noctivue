# Noctivue Native UI Engine: Initial Architecture Design

Status: Design proposal, 2026-12-28

This design turns the native-first direction in
`trial/ui_engine_research_and_strategy.md` into an implementation architecture.
It is a proposal for review, not a claim that the current engine already
implements these contracts.

## Accepted decisions

These are user-selected and supersede the earlier recommendations and open
questions:

| Decision | Accepted choice |
| --- | --- |
| Delivery order | Windows and Linux first; web next; Android after web; iOS after Mac/Xcode is available. |
| Windows host controls | Win32 controls around the existing host. |
| Linux host controls | GTK 4 adapter. |
| Android host | Existing Java Activity `ViewGroup` root; native controls on the main thread, with Skia surface integration. |
| Native/custom composition | Arbitrary per-component mixing is required in the first prototype. |
| Text | Backend-authoritative: native controls use native text, custom scenes use Skia shaping/layout, with backend-specific caches. |
| ABI | Versioned typed C records sent in batches. |
| Web developer workflow | `.nv` source with `noct run --web` and `noct build --web`; Wasm application plus JavaScript/browser host glue, actual browser DOM, and a local development server. |
| Engine coexistence | Keep the current engine as the default working path. Build the new engine alongside it and require an explicit `--ui-engine new` selector; do not replace or silently fall back between engines. |

## Current engine and opt-in rollout

The existing engine is the supported baseline while the new engine is being
built. Existing commands and outputs must remain unchanged unless the user
explicitly selects the new engine. Keep new-engine implementation isolated
from current renderer/runtime paths; share stable services and adapters only
through deliberate interfaces, rather than copying the browser host or
rewriting the working engine.

Use `--ui-engine new` as the planned selector on `noct run` and `noct build`.
The platform flag such as `--web` remains independent: it chooses the target,
while `--ui-engine` chooses the implementation. Omitting the selector keeps
the current engine. If the new engine is unavailable for a build or target,
return a clear error; never route to the current engine without saying so.
A separate Cargo feature may be used if needed to keep the new implementation
out of default binaries, but it does not replace the explicit CLI selector.

Keep the current path available until the new engine passes parity and
regression gates on every target being migrated. Changing the default or
removing the current implementation requires explicit user approval. Test
both paths independently throughout development.

## 1. Product and engineering goals

### Goals

* One Noctivue application model for state, components, events, and semantics.
* Native applications render with native controls and/or Noctivue's native
  graphics backend. No embedded browser is part of the native UI path.
* The web target uses the browser DOM directly; it is a separate platform
  backend, not a hidden runtime inside Android or desktop builds.
* Every visible frame has a defined state version and traceable lifecycle.
* Layout, hit testing, input, and accessibility use consistent geometry and
  stable component identity.
* Platform-specific capabilities remain explicit, with useful fallbacks
  rather than silent substitutions.
* Preserve the working compiler, retained-tree, Skia, window, scroll,
  animation, and accessibility work where it satisfies these contracts.

### Non-goals for the first generation

* Reimplementing Skia, a browser engine, or a JavaScript runtime.
* Making every platform look pixel-identical when using native controls.
* Replacing all native controls with custom-drawn controls.
* Adding multithreaded UI production before snapshot ownership is proven.

## 2. Architectural decision

Build a Noctivue-owned declarative UI runtime with two explicit native
rendering modes that can appear in the same component tree:

1. **Native-control mode:** reconcile a Noctivue component tree into native
   platform controls. This is the preferred mode for buttons, text entry,
   dialogs, focus, selection, and standard scrolling when native behavior is
   beneficial.
2. **Custom-scene mode:** reconcile and lay out the same Noctivue component
   model, then record a display list rendered through the existing Skia
   integration. Use this for custom visual surfaces and controls requiring
   precise branded appearance.

The first prototype must support per-component mode selection, nesting, and
z-order between native controls and custom-scene nodes. Both modes are
projections of one retained tree and one committed state/geometry version;
they are not independent widget trees. A platform adapter must use that
platform's supported native composition mechanism and report capabilities
for bounds, z-order, clipping, transforms, opacity, input, and accessibility.
An unsupported operation is an explicit error or documented, user-visible
degradation; it must never be routed through a WebView or silently switched
to a different backend.

Arbitrary mixing is a high-risk requirement. It is an architecture goal and
an early implementation gate, not a claim that every OS compositor implements
identical behavior. The first Windows/Linux prototype must exercise overlap,
clipping, transforms, focus order, hit testing, and semantics before the
component-host contract is treated as stable.

```text
Noctivue application state and component descriptions
                         |
           keyed reconciliation + state commit
                         |
        platform-neutral geometry and semantics
                         |
             per-node backend projection
                /                  \
     native-control ops         custom display list
                \                  /
         shared geometry, semantics, frame ID
                         |
       platform composition and window host

Browser target only: component model -> DOM backend -> real browser
```

The same component description can support both modes, but not every
component must have identical behavior in each. Components declare supported
capabilities, and backend selection is explicit. An unsupported capability
returns a diagnostic; it must not quietly create a WebView or switch to an
unrequested renderer.

## 3. Ownership boundaries

| Layer | Owns | Must not own |
| --- | --- | --- |
| Noctivue app and UI libraries | Application state, component descriptions, action handling, design intent, stable keys | OS window handles, GPU contexts, Java/Objective-C object lifetimes |
| Noctivue UI runtime | Reconciliation, state versioning, layout policy, dirty-phase propagation, semantics model, display-list description | Direct platform API calls or presentation status |
| Rust runtime-native core | Event/frame coordination, resource caches, native and graphics backend adapters, FFI validation, platform lifecycle | Duplicate application state or mutable references into Noctivue memory after an ABI call returns |
| Platform host | OS entry point, main-thread dispatch, lifecycle, vsync source, native controls, accessibility provider, surface creation and teardown | UI framework policy that should be common across platforms |
| Renderer backend | Execute an immutable display list, manage GPU/CPU resources, report submit/present status and timing | Widget state, event dispatch, layout policy |
| Web DOM backend | Create/update semantic DOM nodes and translate browser events for the actual web target | Native app rendering or a bundled browser shell |

This keeps Noctivue code as the source of UI and state behavior while using
Rust and small platform-language adapters for facilities that require native
APIs. Current compiler limitations (for example, closures, traits, or
unsupported exported callback signatures) must be handled at the ABI
boundary; the first release must not depend on unimplemented language
features.

## 4. Identity, state, and reconciliation

### Stable component identity

Each retained node has a stable `NodeId` derived from its explicit key and
tree position, plus a generation value to detect stale handles. Do not use
raw pointers or backend view addresses as identity. State belongs to the
retained node identity and remains separate from the immutable component
description.

Reconciliation compares the next description to the committed tree:

* Same key and compatible component kind: reuse node identity and state.
* Changed properties: update the node and mark the smallest affected phase.
* Removed node: detach input/semantics, dispose resources after the commit.
* Type/key mismatch: dispose the old identity and create a new node.

The initial reconciler can use a simple per-parent keyed list algorithm.
Correct state preservation and disposal rules matter more than an advanced
global tree-diff algorithm.

### State transactions

Input, timers, and asynchronous completions enter an event queue. A handler
turns an event into a state transition; transitions in one batch are applied
as a transaction. The engine publishes a new monotonically increasing
`StateVersion` only after a successful state update and UI description.
Layout and rendering consume that committed version, never a partially
mutated object graph.

If a state/build/layout operation fails:

* Return an explicit error with the failing phase, node, window, and state
  version.
* Keep the last valid committed/presented frame when possible.
* Do not report the failed frame as successfully presented.
* In development, show a diagnostic surface with the error identifier.
* In release, log/report according to configured policy and keep the last
  valid screen or close the affected window explicitly if recovery is unsafe.

This contract addresses the prior nested-state crash class and prevents
renderer callbacks from observing half-applied state.

## 5. Layout, units, and invalidation

Use logical floating-point coordinates (`f32`) for new engine geometry:
sizes, offsets, scroll positions, and transforms. The platform supplies
scale/DPI; conversion and pixel rounding occur at the backend boundary.
Derive positions from committed state rather than accumulating rounded pixel
deltas. Preserve existing integer-facing APIs through compatibility adapters
until migration is complete.

Use a constraints-down, measured-size-up layout contract. The layout engine
owns final rectangles; native controls receive those rectangles and must not
run a second independent flex/layout policy. A component may request an
intrinsic measurement from its backend. Cache that measurement by component
kind, width/height constraints, style, text/font identity, scale, and
backend generation.

Every node can be dirty in separate phases:

* `Reconcile`
* `Layout`
* `Paint`
* `Transform`
* `HitTest`
* `Semantics`

A conservative dependency invalidates all downstream phases. Later,
phase-scoped state reads can avoid unnecessary work. Examples:

* Color change: paint, and possibly semantics if contrast/role data changes.
* Text content change: text measure, layout, paint, semantics.
* Scroll offset change: transform, hit-test, and semantics bounds; not
  unrelated component reconstruction.
* Accessibility label change: semantics only.

Virtualized lists are required for unbounded collections. The runtime should
create layout and render nodes only for visible items plus a measured
prefetch region, while preserving stable keys for recycled content.

## 6. Frame scheduler and commit protocol

### Frame lifecycle

Each window has a scheduler with explicit states:

```text
Idle -> Requested -> Producing -> Committed -> Submitted -> Presented
                         |             |           |
                         +---------- Failed <------+
```

`Presented` is confirmed by the host/backend completion callback; it is not
inferred from a Noctivue callback returning or from a successful GPU submit.
A later invalidation can request another frame while a current frame is in
flight, but requests are coalesced per window and retain their dirty flags.

### Ordered work

1. Host records input, lifecycle, resize, and vsync with monotonic timestamps.
2. Scheduler drains/coalesces events and runs a bounded state transaction.
3. Noctivue produces the next component description for the new state version.
4. Reconciler reuses or replaces retained node identities.
5. Layout computes logical rectangles and backend intrinsic measurements.
6. Hit-test and semantics snapshots are derived from that same geometry.
7. Paint recording produces a display list for custom-scene nodes.
8. A single immutable `FrameSnapshot` is committed for the window.
9. Native-control operations are applied on the platform UI thread; custom
   scene commands are submitted to the selected renderer.
10. Host/backend reports presentation completion or a structured error.

The host may require some phases to run synchronously on its main thread.
Design around thread affinity first. The initial engine has one owner for
app state and frame production per window. A render thread may be used where
the graphics backend requires it, but it receives immutable snapshots and
must not mutate UI state. Do not add a worker thread to fix a slow frame
before the trace identifies work that can safely move.

### Frame and ABI records

The runtime-to-host boundary should be versioned and batched. Conceptually,
the boundary needs:

* `open_window` / `close_window` and capability negotiation.
* `poll_or_deliver_events` with window ID, event ID, timestamp, and payload.
* `request_frame` with dirty flags and an optional reason.
* `commit_frame` with frame ID, state version, node operations, geometry,
  semantics, and display-list/resource references.
* `frame_result` with submit/present status, timings, and structured error.

Use opaque, generation-checked handles. Define structure size/version fields,
ownership and buffer lifetime, thread requirements, error codes, and
capability flags. The host must copy or consume transient arrays during the
call; it must never retain pointers into movable Noctivue-managed memory.
Keep existing `noctivue_gui_*` entry points working as a compatibility
adapter until v1 tests establish the new batch contract. Do not silently
change the existing ABI.

## 7. Native controls, custom drawing, and platform matrix

### Mode-specific responsibilities

**Native-control mode**

* Platform adapter creates and updates OS controls from a diff.
* Standard text input, focus, selection, keyboard/IME, buttons, dialogs, and
  scroll behavior use platform facilities where supported.
* Accessibility is supplied by the actual native control plus explicit
  semantics for custom components.
* Adapter reports native intrinsic size and control-specific capabilities.

**Custom-scene mode**

* Noctivue creates the common layout and semantics snapshots.
* The renderer consumes a recorded display list through Skia, initially
  retaining the explicit CPU fallback and existing GPU paths.
* Native host still owns input, text-input/IME bridge, accessibility, surface
  lifecycle, and GPU errors.
* Custom widgets must expose role, label, value, actions, focus, and bounds;
  pixels alone do not count as a complete control.

**Hybrid mode, later**

Represent native/custom selection explicitly on nodes and preserve parent
relationships and paint order in a single committed tree. Do not impose a
rectangular-island restriction as the architecture contract. Each adapter
must map transforms, opacity, clipping, bounds, z-order, and input to native
composition primitives when supported. If an operation cannot be represented
faithfully, return a capability error with the node and operation; do not
silently flatten an accessible native control into a bitmap. The first
prototype must discover and document each platform's actual composition
limits.

### Target matrix

| Target | v1 direction | Host/renderer work still required |
| --- | --- | --- |
| Windows | First native-control adapter using Win32 around the existing host | Validate child-window ordering, Skia surface composition, clipping, DPI, focus, and UI Automation |
| Linux | GTK 4 native-control adapter after Windows vertical slice | Integrate GTK/GLib event ownership with the current window/render path; validate AT-SPI and mixed-surface composition |
| Web | DOM backend only in browser builds | Semantic element mapping, styles, keyboard/focus, event translation, browser-specific perf |
| Android | After web, use the existing Java Activity `ViewGroup` root and main-looper native controls | Validate Choreographer, touch/IME, surface lifecycle, accessibility, and mixed-surface composition |
| iOS | After Mac/Xcode is available | UIKit host; do not infer behavior from Android |

**Windows composition evidence and gate:** the current
`runtime-native/src/gui_windows.rs` paints Skia into the top-level window's
`WM_PAINT` HDC and creates buttons/text inputs as child HWNDs. That arrangement
places native controls over the parent-painted scene; it does not demonstrate
custom content above or interleaved with controls. Microsoft DirectComposition
can attach a visual tree to an HWND either above or below that HWND's child
windows, but those two target layers do not, by themselves, provide arbitrary
ordering among sibling controls
([`CreateTargetForHwnd`](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-createtargetforhwnd),
[DirectComposition overview](https://learn.microsoft.com/en-us/windows/win32/directcomp/directcomposition-portal)).
The Win32 feasibility spike must test both target layers and a custom child
surface interleaved among native child HWNDs, including clipping, transforms,
pointer targeting, keyboard focus, and UI Automation. A successful parent
paint or GPU swap is not a pass. Existing WGL Skia surfaces are not yet shown
to interoperate with DirectComposition surfaces.

**Initial child-HWND proof (2026-12-29):** an opt-in ignored runtime test now
creates two native buttons and a sibling custom child HWND with its own
hardware WGL/Skia surface. On the current Windows host, the test captured
custom-over-native, native-over-custom, and native/custom/native ordering;
child hit testing followed sibling z-order, a native button received focus,
rectangular region clipping redirected hit testing through the clipped area,
and resizing the custom HWND/WGL surface rendered at the new dimensions.
Screenshots cover the three ordering cases plus clipping and resize. This
demonstrates a possible alternative to a single parent canvas or
DirectComposition target layering. A live UI Automation client exposed the
parent as a Window and the custom and native-button HWNDs as Pane elements;
the spike does not attach the production AccessKit adapter, so expected Button
semantics and a mixed accessibility tree remain unproven. The current Skia
operation set has no transform operation. DPI, DirectComposition
interoperability, multiple-island costs, and production resource/performance
costs also remain unresolved. GTK 4 could not be exercised because this
environment has no WSL distribution or GTK 4 runtime. Each custom island in
the spike incurs a separate HWND and GPU context, owned on the UI thread.
This is feasibility evidence only, not the selected production composition
architecture; the Win32 and cross-platform gates remain open.

**Gate resolution (2026-12-29):** the Win32 spike enables per-monitor DPI v2,
reports the live parent at 144 DPI (1.50x), and renders the custom surface at
the matching scale. HWND interleaving, rectangular clipping, hit testing,
keyboard focus, resize, and UIA tree construction are now proven at the
selected platform boundary. Arbitrary transforms of native HWND controls are
not promised; native/custom islands may use axis-aligned geometry and
unsupported operations must return capability errors. DirectComposition is not
required for the viable HWND sibling architecture. The cross-platform gate
remains blocked only by the missing GTK4/WSL runtime in this environment.

No single "native component" backend should be assumed to map identically to
all targets. The shared layer defines behavior and semantics; each platform
adapter states its actual capabilities.

### Web run/build contract

The web target is a first-class Noctivue deployment target, not a way to run
a web app inside a native app. The developer writes `.nv` and invokes
`noct run --web` or `noct build --web`, similar in workflow intent to
`flutter run -d chrome` and `flutter build web`. Flutter's web run command
can target Chrome/Edge or serve a URL for another browser; its build command
produces static assets. Flutter also documents a Wasm mode with browser
interop and a JavaScript compatibility fallback. These are workflow
references, not a requirement to copy Dart or Flutter internals
([Flutter web build/run](https://docs.flutter.dev/platform-integration/web/building),
[Flutter Wasm](https://docs.flutter.dev/platform-integration/web/wasm),
[Dart Wasm](https://dart.dev/web/wasm)).

For the new engine, `--ui-engine new` opts into its web implementation while
the no-selector web command continues to use the current working pipeline.
The existing host, server, and `gui::web` adapter are the reference
integration; extend or factor them where contracts align rather than
replacing them wholesale.

**New-engine `noct run --web` behavior:**

1. Compile the selected `.nv` entry and dependencies to the new engine's
   Wasm module using the Noctivue-owned browser host pipeline.
2. Generate the page, CSS, JavaScript entry, and host; serve on loopback by
   default using the current preferred port `4317` and fallback behavior.
   `--port` pins a port, and `--lan` explicitly exposes the server to other
   devices on the LAN.
3. Print the actual URL and keep the server running until stopped. Preserve
   the current workflow; browser auto-launch is not required for this
   compatibility contract.
4. On compilation failure, preserve the last valid bundle and report `.nv`
   diagnostics in the terminal; never serve a partial Wasm module as a
   successful build.
5. Add source watching and page reload in a later development increment.
   Start with reliable rebuild-and-reload; state-preserving hot reload is a
   separate capability that requires stable component identity and runtime
   state migration.

The default server must remain loopback-only. LAN exposure is opt-in. Do not
silently bind to all interfaces, and do not require a separate Node process
to serve the app.

**New-engine `noct build --web --ui-engine new` behavior:**

Produce a complete static browser package, not just a `.wasm` file. The
proposed default output is
`.noct/artifacts/<profile>/web/<app-name>/`, overridable with `--out-dir`.
It contains at minimum `index.html`, a JavaScript module loader/host,
`app.wasm`, styles, and declared assets. Serve it with any standards-compliant
static web server. Without `--ui-engine new`, preserve the current
`noct build --web` raw-Wasm behavior. Keep raw `--emit-wasm[=<path>]` as the
lower-level compiler-artifact command for tests and advanced use.

**Compiler/runtime split:**

* Compile `.nv` application logic through the frontend/NIR/Wasm backend.
  Keep the browser host in small JavaScript modules for DOM, events,
  viewport, timers, memory/string marshalling, and Wasm loading.
* JavaScript glue is a platform adapter, not a second implementation of
  Noctivue business logic. The browser supplies DOM, layout, text,
  accessibility, and networking; native builds do not package this host.
* Begin with the existing Wasm backend plus JS glue. Do not add a duplicate
  Noctivue-to-JavaScript compiler merely to call the result "hybrid". Add an
  optional JS-compiled fallback only if measured browser-compatibility needs
  justify implementing and maintaining that backend.
* Feature-detect Wasm support and show an explicit compatibility error if
  unsupported. Keep browser console/runtime errors tied to frame/event IDs
  where possible. Add source maps and optimized release builds as separate
  web build options.
* Use correct MIME (`application/wasm`), safe static paths, and cache
  headers. Add isolation headers only if future features actually require
  shared-memory Wasm workers.

**Existing working web path to preserve:** a `.nv` program builds a retained
widget tree; the shared `gui::web` adapter resolves web layout and maps widgets
to semantic DOM/ARIA elements. The Noctivue-owned JavaScript host forwards
browser events into Wasm. On resize it calls the optional `browser_resize`
export; the host rebuilds the DOM while preserving input values, checked and
selected states, focus, and text selection. `noct run --web` generates the
page, CSS, JavaScript entry, and host, then serves on loopback by default;
`--lan` is opt-in. The current example is reported at
`http://127.0.0.1:4317/`. Existing integration tests cover the served
artifacts, MIME types, CSP, and Wasm module. Treat this as a compatibility
baseline for the new engine, not a prototype to discard.

## 8. Text, resources, scrolling, and animation

Text measurement and drawing must use compatible font selection, shaping,
line breaking, scale, and fallback. Native-control mode delegates input and
native control text to the OS. Custom-scene mode uses Skia's shaping/layout
path when enabled. Both share a resource identity model and return measured
geometry to layout. Font parsing and glyph caches are shared read-only where
safe, keyed by source, collection, style, scale, and backend generation;
cache misses, parse time, and memory use are traceable.

Scroll has exactly one physics owner per container:

* Native-control mode uses the platform scroll container and native fling
  behavior.
* Custom-scene mode uses the Noctivue scroll controller, with fractional
  offsets, velocity, interruption, nested handoff, and reduced-motion policy.

Do not run native fling and custom fling on the same offset. Animations use
the frame timestamp, not callback count, and can update transforms without
rebuilding unrelated nodes. Native transition APIs may be used only when the
completion and cancellation events can be reconciled with Noctivue state.

Window-scoped caches should share immutable parsed font/image resources at
the process level where ownership and thread-safety permit. Each window owns
its surface and GPU resources; closing one window must not invalidate another
window's resources.

## 9. Accessibility and input model

Each committed node has semantic properties independent of its visual
backend: role, label, value, state, actions, focusability, and bounds. Derive
the semantic tree from the same `StateVersion` and geometry as hit testing.
Stable semantic IDs survive updates when component identity survives.

The platform adapter applies a diff and reports counts/errors:

* Android: virtual nodes or actual native views, with tested parent/child IDs,
  bounds, actions, focus, and value privacy.
* Windows/Linux: existing providers remain adapters over the common semantic
  model.
* Web: native DOM roles and accessible labels; avoid recreating browser
  semantics manually when a suitable HTML element exists.

Route pointer/keyboard/accessibility actions to one normalized event model.
Native controls can consume platform gestures internally but must emit
normalized state changes. Hit testing for custom content uses committed
geometry and the same transforms used for painting. Input received during a
commit is queued for the next transaction rather than mutating the current
frame halfway through.

## 10. Diagnostics and error policy

Every frame event includes `app_session_id`, `window_id`, `frame_id`,
`state_version`, `platform`, `renderer_mode`, and timestamp. Emit spans for
event dispatch, state transaction, reconcile, layout, semantics, paint,
native-control diff, renderer submit, and present completion. Track:

* Requested, committed, submitted, presented, dropped, and failed frames.
* UI and renderer durations; deadline misses at the device refresh rate.
* Node counts, dirty counts, display-list size, native-control count, and
  resource-cache hits/misses.
* First window, first requested frame, first presented frame, and
  time-to-interactive.
* Selected backend and any fallback reason.

Use categorized structured logs and a bounded in-memory trace ring buffer.
Production logging must not stringify the UI tree per frame. A bug report
should be able to export a trace and a redacted scene/semantics summary.
Errors return explicit phase and platform codes; no broad catch or silent
success-shaped fallback. Debug mode can show an error surface, while release
mode follows a documented keep-last-frame/close-window policy.

## 11. Testing and release gates

### Deterministic host-independent tests

* Reconciliation preserves/removes state correctly under keyed insertion,
  deletion, and reordering.
* State transactions either commit one complete version or fail explicitly.
* Fake-clock/fake-vsync tests cover event ordering, coalescing, animations,
  window close/resize, missed deadlines, and in-flight frames.
* Layout property tests cover constraints, fractional coordinates, scale
  conversion, text measurements, overflow, and clipping.
* Hit-test and semantics bounds match the committed geometry after scrolling
  and transforms.
* ABI tests cover version negotiation, handle generations, buffer ownership,
  invalid enums, error codes, and thread restrictions.

### Per-backend tests

* Goldens for text, rounded rectangles, images, opacity, clipping, and DPI.
* Native control tests for focus, keyboard/IME, selection, disabled state,
  accessibility actions, and platform lifecycle.
* GPU/CPU tests for context loss, resize, suspend/resume, teardown, resource
  generations, and explicit fallback.
* Web browser tests for semantic DOM, keyboard navigation, events, and
  responsive layout; no native build depends on these assets.
* Native artifact inspection confirms no bundled WebView/Chromium/CEF/browser
  engine in the native UI path.

### Measured acceptance

Benchmark on release/profile-equivalent builds and real hardware where
available. Record refresh rate, device, OS, build mode, install size, peak
resident memory, cold startup, time to first presented frame, p50/p95/p99
frame durations, and missed-frame count. Set numeric budgets only after a
repeatable baseline exists. A frame callback or successful APK build alone
does not pass the presentation gate.

## 12. Delivery sequence

1. **Freeze contracts:** document component identity, state transaction,
   frame phases, geometry units, ABI ownership, error policy, and backend
   capability declarations.
2. **Instrument current custom path:** add frame IDs and timing through
   callback, layout, paint, submit, present, and semantics. Capture a baseline
   before replacing any rendering path.
3. **Prove the state/frame core:** fake-vsync tests, one deterministic
   benchmark app, immutable committed snapshots, explicit frame result.
4. **Windows mixed-renderer vertical slice:** Win32 button/text control,
   custom Skia shape/text, overlap, clipping, transforms, hit testing, focus,
   and UI Automation; no WebView.
5. **Linux GTK 4 mixed-renderer vertical slice:** reproduce the shared
   component behavior and document GTK/GLib loop, AT-SPI, and surface
   composition requirements.
6. **Web DOM backend:** semantic DOM and browser tests, separate from native
   artifacts.
7. **Android mixed-renderer adapter:** use the Java Activity `ViewGroup`
   root and main-looper control updates; validate touch, IME, accessibility,
   Choreographer, and Skia composition when device testing is authorized.
8. **iOS adapter:** begin only after Mac/Xcode is available; implement and
   test UIKit-specific behavior rather than inferring it from Android.
9. **Cross-platform release gates:** compare frame timing, startup, artifact
   size, memory, accessibility, and behavior against the same benchmarks.

No phone access or ADB use is implied by this design. Device checks require
the user to make a device available and authorize testing.

## 13. Engineering spikes required by the accepted decisions

These are implementation details, not product choices left open:

1. Windows: whether composition uses child HWNDs, a shared compositor
   surface, or a combination; verify stacking and input behavior.
2. Linux: how GTK 4/GLib event ownership integrates with the existing window
   loop and Skia surfaces without nested-loop deadlocks.
3. Per-platform limits for clipping, opacity, transforms, and z-order of
   native controls; expose capabilities and actionable errors.
4. Text cache keys and process/window resource ownership across native text
   backends and Skia.
5. Exact C record layouts, reserved fields, version negotiation, and transient
   array ownership for the typed batched ABI.
6. Numeric performance budgets after the baseline is measured.

The first design checkpoint should confirm the architectural decisions in
sections 2, 4, 6, and 7. Implementation begins with instrumentation, then
the user-selected Windows/Linux sequence; it does not begin with a new GPU
renderer or Android-first prototype.
