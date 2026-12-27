# Cross-Platform UI Engine: Architectural Plan

Date: 2026-12-15. Companion to `trial/findings1.md`.

## 1. Vision

A cross-platform UI engine that powers Noctivue applications on Linux,
Windows, Android, and web browsers. macOS support is deferred until
hardware is available for testing.

The engine has three planned generations:

1. **Skia generation** (interim): Skia provides GPU-accelerated 2D
   rendering, text shaping, and compositing. The Noctivue-language UI
   layers (`stdlib/gui/`, `libs/gui/`) remain unchanged. The Rust
   rendering backend is replaced behind the existing `extern "C"` ABI.

2. **Hybrid generation** (transitional): As Noctivue gains traits,
   closures, and generics, higher-level UI systems migrate from Rust
   to Noctivue. Skia remains the rendering backend but the component
   model, layout engine, and event dispatch are Noctivue-native.

3. **Noctivue-native generation** (long-term): A custom rendering
   engine written in Noctivue replaces Skia. It combines the best
   aspects of Skia, wgpu, and the lessons learned from generations
   1 and 2. This generation begins when the language can properly
   write itself (P0 features from FINDINGS.md are complete, traits
   and closures work, and the custom runtime-native is operational).

---

## 2. Architecture layers

```
┌─────────────────────────────────────────────────────┐
│  Application code (Noctivue)                        │
│  import ui                                          │
├─────────────────────────────────────────────────────┤
│  Feature libraries (Noctivue)                       │
│  libs/gui/button, libs/gui/menus, ...               │
├─────────────────────────────────────────────────────┤
│  UI facade (Noctivue)                               │
│  stdlib/packages/ui/                                │
├─────────────────────────────────────────────────────┤
│  Platform-neutral UI model (Noctivue)               │
│  stdlib/gui/ — widgets, layout, events, retained    │
│  tree, renderer, controls, design, pipeline         │
├─────────────────────────────────────────────────────┤
│  ABI boundary: extern "C" noctivue_gui_*            │
├─────────────────────────────────────────────────────┤
│  Rendering backend (Rust)                           │
│  Generation 1: Skia (skia-safe)                     │
│  Generation 3: Noctivue-native renderer             │
├─────────────────────────────────────────────────────┤
│  Platform layer (Rust)                              │
│  winit (Linux, Android), Win32 (Windows), DOM (Web) │
├─────────────────────────────────────────────────────┤
│  GPU / display                                      │
│  Vulkan, D3D, OpenGL, Metal, WebGPU, softbuffer     │
└─────────────────────────────────────────────────────┘
```

The key architectural invariant: **the ABI boundary is the stability
contract.** Everything above it is Noctivue. Everything below it is
Rust (generation 1-2) or Noctivue (generation 3). The ABI can evolve
but changes must be coordinated across both sides.

---

## 3. Rendering backend: Skia generation

### 3.1 Why Skia

Skia provides:
- GPU-accelerated 2D rendering (Vulkan, Metal, D3D, OpenGL, CPU)
- Path rendering with anti-aliasing
- Text shaping (HarfBuzz) and rendering
- Image decoding and rendering
- Clipping (rectangular and path-based)
- Layer compositing with opacity
- Color space management
- PDF and SVG output

Skia eliminates the need to build a 2D rendering library on top of
wgpu. The alternative (wgpu + custom 2D renderer) would require 8-12
weeks of additional work for rectangle rendering, glyph atlas
management, clipping, and compositing — all of which Skia provides
out of the box.

The trade-off: Skia is a ~30 MB C++ dependency. This is acceptable
for the interim generation. The Noctivue-native renderer (generation
3) will eliminate this dependency.

### 3.2 Integration plan

The Skia backend replaces the rendering path **behind the existing
ABI**. No Noctivue code changes.

#### Step 1: Replace `gui_native.rs` rasterization

Replace the `rasterize()` function in `gui_native.rs`:

- Current: iterates `DrawCommand` list, writes to `Vec<u32>` pixel
  buffer, presents via softbuffer.
- New: iterates `DrawCommand` list, draws to a Skia `Canvas` backed
  by a GPU surface, presents via Skia's swap chain.

The `App` struct, event handling, control management, and
`with_app` pattern remain unchanged.

Mapping of existing `DrawCommand` to Skia operations:

| DrawCommand | Skia operation |
| --- | --- |
| `FillRect(x, y, w, h, color)` | `canvas.draw_rect(rect, paint)` |
| `Text(x, y, text, color, font)` | `canvas.draw_str(text, point, font, paint)` |
| `Image(x, y, w, h, id)` | `canvas.draw_image_rect(image, src, dst, paint)` |
| `PushClip(x, y, w, h)` | `canvas.save(); canvas.clip_rect(rect)` |
| `PopClip` | `canvas.restore()` |

#### Step 2: Replace `gui_windows.rs` rendering

Replace GDI/GDI+ rendering with Skia on Windows. Skia can target
Direct3D or OpenGL on Windows. The Win32 window management
(`CreateWindowExW`, `window_proc`, event handling) remains unchanged.

#### Step 3: Android Skia surface

Skia supports Android's `ANativeWindow` directly. Replace the
softbuffer surface with a Skia GPU surface.

### 3.3 Text rendering with Skia

Skia includes HarfBuzz for text shaping. This means:
- Correct rendering of Arabic, Devanagari, CJK, and other complex
  scripts.
- Ligatures and contextual substitution.
- Font fallback chains.

The existing `noctivue_gui_draw_text` ABI accepts a C string and
font ID. Skia can render this directly. No ABI change needed.

For the Noctivue-native renderer (generation 3), rustybuzz + custom
layout will replace Skia's text pipeline.

---

## 4. Scrolling subsystem

### 4.1 Architecture

Scrolling is implemented as a Rust module in `runtime-native` with
`extern "C"` entry points. The Noctivue layer (`stdlib/gui/scroll.nv`)
provides the API.

### 4.2 Input sources

| Source | Platform | Characteristics |
| --- | --- | --- |
| Mouse wheel | Linux, Windows | Discrete steps (120 units = 1 click) |
| Trackpad | Linux, Windows | Continuous, high-resolution deltas |
| Touch | Android, Web | Direct manipulation with inertia |
| Keyboard | All | Page Up/Down, arrow keys |

### 4.3 Physics model

- **Velocity tracking:** Exponential moving average over the last
  100ms of input samples.
- **Momentum:** When input ends, continue with decelerating velocity.
  `v(t) = v0 * e^(-friction * t)`. Stop when `|v| < threshold`.
- **Friction:** Platform-tuned. Desktop: ~0.003/ms. Android touch:
  ~0.015/ms.
- **Overscroll:** Spring physics at boundaries.
  `F = -k * displacement`. Critically damped spring for return.
- **Scroll chaining:** When a nested container reaches its boundary,
  propagate remaining delta to the parent.

### 4.4 API

```
// Rust extern "C" functions
noctivue_gui_scroll_create(id: i64) -> i32
noctivue_gui_scroll_input(id: i64, delta_x: f64, delta_y: f64, source: i32) -> i32
noctivue_gui_scroll_tick(id: i64, dt_ms: f64) -> i32
noctivue_gui_scroll_offset(id: i64) -> f64  // current Y offset
noctivue_gui_scroll_offset_x(id: i64) -> f64
noctivue_gui_scroll_set_content_size(id: i64, width: i64, height: i64) -> i32
noctivue_gui_scroll_set_viewport_size(id: i64, width: i64, height: i64) -> i32
noctivue_gui_scroll_is_animating(id: i64) -> i32
noctivue_gui_scroll_destroy(id: i64) -> i32
```

### 4.5 Virtualization

For lists with 1000+ items:
- Only instantiate widgets visible in the viewport plus a buffer
  zone (2× viewport height above and below).
- Maintain a mapping from scroll offset to item index.
- Recycle widget instances as they scroll out of view.
- Implemented in Noctivue (`stdlib/gui/virtual_list.nv`), not Rust.

---

## 5. Animation system

### 5.1 Architecture

Animation scheduling runs in Rust (frame-synchronized tick).
Animation definitions and property bindings are in Noctivue.

### 5.2 Easing functions

Implemented in Rust for performance:
- Linear
- Ease-in, ease-out, ease-in-out (cubic-bezier)
- Spring (critically damped, under-damped, over-damped)
- Custom cubic-bezier curves

### 5.3 API

```
noctivue_gui_animation_create(id: i64, duration_ms: f64, easing: i32) -> i32
noctivue_gui_animation_start(id: i64) -> i32
noctivue_gui_animation_tick(id: i64, dt_ms: f64) -> f64  // progress 0.0..1.0
noctivue_gui_animation_is_running(id: i64) -> i32
noctivue_gui_animation_destroy(id: i64) -> i32
```

The Noctivue layer interpolates property values using the progress:
```
let progress = animation_tick(anim_id, dt)
let current_x = start_x + (end_x - start_x) * progress
```

---

## 6. Web target: DOM mode

### 6.1 Architecture

The web target compiles the Noctivue widget tree logic to WASM.
Instead of calling `noctivue_gui_*` rendering functions, it
translates the widget tree to semantic HTML.

### 6.2 Widget → HTML mapping

| WidgetKind | HTML element |
| --- | --- |
| Label | `<span>` |
| Button | `<button>` |
| TextField | `<input type="text">` |
| TextArea | `<textarea>` |
| PasswordField | `<input type="password">` |
| CheckBoxKind | `<input type="checkbox">` |
| RadioButtonKind | `<input type="radio">` |
| SwitchKind | `<button role="switch">` |
| SliderKind | `<input type="range">` |
| Select | `<select>` |
| HeadingKind | `<h2>` (level from context) |
| Paragraph | `<p>` |
| ImageKind | `<img>` |
| Container/Row/Column | `<div>` with flexbox CSS |
| ScrollView | `<div>` with `overflow: auto` |
| Modal/DialogKind | `<dialog>` |
| ListKind | `<ul>` |
| ListItemKind | `<li>` |
| DataTable | `<table>` |
| Tabs | `<div role="tablist">` |
| TabKind | `<button role="tab">` |

### 6.3 Accessibility

`AccessibilityRole` maps to ARIA roles:

| AccessibilityRole | ARIA role |
| --- | --- |
| PushButton | `button` |
| Link | `link` |
| CheckBoxRole | `checkbox` |
| RadioButtonRole | `radio` |
| SwitchRole | `switch` |
| SliderRole | `slider` |
| ComboBox | `combobox` |
| ListRole | `list` |
| ListItemRole | `listitem` |
| Table | `table` |
| TabRole | `tab` |
| MenuItemRole | `menuitem` |
| DialogRole | `dialog` |
| AlertRole | `alert` |
| ProgressIndicator | `progressbar` |
| ImageRole | `img` |

### 6.4 CSS generation

`DesignTokens` from `stdlib/gui/design.nv` map to CSS custom
properties:

```css
:root {
  --nv-background: rgb(250, 250, 252);
  --nv-surface: rgb(255, 255, 255);
  --nv-foreground: rgb(32, 34, 38);
  --nv-accent: rgb(40, 110, 220);
  --nv-border: rgb(190, 192, 198);
  --nv-spacing-xs: 4px;
  --nv-spacing-sm: 8px;
  /* ... */
}
```

### 6.5 Canvas/WebGPU mode (opt-in)

Applications that need pixel-perfect rendering can opt into canvas
mode. This compiles the Skia backend to WASM (via Skia's
CanvasKit/WebGL path) and renders to a `<canvas>` element.

Trade-offs documented in findings1.md: no native accessibility, no
text selection, no find-in-page. Applications must provide their own
accessibility layer (shadow DOM or ARIA live regions).

---

## 7. Dependency graph

Arrows mean "depends on". Items marked ✓ already exist.

```
Platform layer (winit, Win32, DOM)
    │
    ▼
Skia rendering backend ──────────────────────┐
    │                                        │
    ▼                                        ▼
Text shaping (Skia HarfBuzz)          GPU surface management
    │                                        │
    ▼                                        │
Text measurement API ◄───────────────────────┘
    │
    ▼
Layout engine ✓ (stdlib/gui/layout.nv)
    │  (needs text measurement for intrinsic sizing)
    ▼
Widget tree ✓ (stdlib/gui/widget.nv, retained.nv)
    │
    ├──────────────┬──────────────┬──────────────┐
    ▼              ▼              ▼              ▼
Scrolling      Animation     Themes ✓       Accessibility
(C3, new)      (C4, new)     (design.nv)    bridges (C6)
    │              │
    ▼              ▼
Input system ✓ (events.nv, controls.nv)
```

### Critical path

1. Skia backend (C1) — unblocks GPU rendering
2. Text measurement API — unblocks intrinsic layout sizing
3. Scrolling (C3) — unblocks fluid interaction
4. Animation (C4) — unblocks motion and transitions
5. Web target (C7) — unblocks browser deployment

Items 3 and 4 can proceed in parallel. Item 5 is independent of
1-4 (it uses DOM, not Skia).

---

## 8. Phased roadmap

### Phase 1: Skia backend on Linux and Windows (6-8 weeks)

**Objective:** Replace softbuffer/GDI with Skia behind the existing
ABI.

**Deliverables:**
- `skia-safe` integration in `runtime-native`
- Skia GPU surface on Linux (Vulkan or OpenGL via winit)
- Skia GPU surface on Windows (Direct3D or Vulkan)
- `DrawCommand` → Skia canvas operations
- Text rendering via Skia's text pipeline
- Image rendering via Skia's image decoding
- Clipping via Skia's `save()`/`clipRect()`/`restore()`

**Exit criterion:** `examples/ui_m2` renders on Linux and Windows
through Skia with GPU acceleration. Visual output matches or exceeds
the existing softbuffer/GDI output. Anti-aliased text and rectangles.

**Testing:** Differential comparison against existing renderer output.
Performance comparison (frame time, memory usage).

### Phase 2: Scrolling and animation (4-6 weeks)

**Objective:** Fluid scrolling and motion.

**Deliverables:**
- Scroll physics engine in Rust
- `extern "C"` scroll API
- `stdlib/gui/scroll.nv` Noctivue module
- Animation scheduler in Rust
- `extern "C"` animation API
- Extended `stdlib/gui/motion.nv`
- Sub-pixel scroll offset rendering (C8)

**Exit criterion:** A 10,000-item list scrolls fluidly with inertia
on Linux (mouse wheel + trackpad) and Windows (mouse wheel).

### Phase 3: Android (3-4 weeks)

**Objective:** First-class Android support.

**Deliverables:**
- Skia GPU surface on Android (Vulkan or OpenGL ES)
- Touch → scroll physics integration
- Choreographer frame scheduling
- APK build pipeline (existing foundation)

**Exit criterion:** A Noctivue GUI app runs on a physical Android
device with touch scrolling, text input, and correct DPI.

### Phase 4: Web DOM target (4-6 weeks)

**Objective:** Browser deployment.

**Deliverables:**
- Widget tree → semantic HTML translation
- CSS generation from design tokens
- DOM event → Noctivue event translation
- ARIA attributes from accessibility roles
- Canvas/WebGPU opt-in mode (Skia CanvasKit)

**Exit criterion:** A Noctivue GUI app renders in Chrome and Firefox
with working accessibility (screen reader tested).

### Phase 5: Language features for UI (ongoing, parallel)

**Objective:** Enable ergonomic UI development in Noctivue.

**Deliverables (in priority order):**
1. Capturing closures (A12) — ergonomic event handlers
2. Traits (A11) — extensible widget rendering
3. Generics (A13) — typed containers and event handlers
4. `defer` (A14) — automatic resource cleanup

These proceed in parallel with phases 1-4. Each feature immediately
improves the Noctivue UI development experience.

### Phase 6: Accessibility bridges (3-4 weeks)

**Objective:** Assistive technology support on native platforms.

**Deliverables:**
- UI Automation provider (Windows)
- AT-SPI bridge (Linux)
- AccessibilityService (Android)

**Exit criterion:** A screen reader can navigate a Noctivue GUI app
on each platform.

### Phase 7: Multi-window and advanced features (ongoing)

- Multi-window support (C5)
- Advanced components in Noctivue
- Performance optimization
- Production readiness

---

## 9. First engineering milestone

**"Skia rectangle on Linux"**

1. Add `skia-safe` to `runtime-native/Cargo.toml` dependencies.
2. In `gui_native.rs`, create a Skia `DirectContext` from the
   existing winit window.
3. Replace the `rasterize()` function: instead of writing to
   `Vec<u32>` and presenting via softbuffer, draw to a Skia
   `Canvas` and present via Skia's surface.
4. Implement `FillRect` → `canvas.draw_rect()`.
5. Implement `Text` → `canvas.draw_str()`.
6. Implement `PushClip`/`PopClip` → `canvas.save()`/`canvas.restore()`.
7. Run `examples/ui_m2` and verify visual output.

This changes exactly one thing (the pixel output path) while
preserving the entire Noctivue layer, the ABI, the event model,
the widget system, the layout engine, and the retained tree.

Estimated effort: 2-3 weeks for a developer familiar with Skia.

---

## 10. The Noctivue-native renderer (generation 3)

This section is intentionally brief. Generation 3 begins when:

- The P0 language features from FINDINGS.md are complete.
- Traits and closures work.
- The custom runtime-native is operational.
- Generations 1-2 have shipped and provided real-world feedback.

The Noctivue-native renderer will:

- Target wgpu (or a Noctivue-native GPU abstraction) for cross-
  platform GPU access.
- Implement its own 2D rendering pipeline (quad instancing, SDF
  rounded rectangles, glyph atlas, path tessellation).
- Use rustybuzz for text shaping (called via FFI from Noctivue).
- Implement its own text layout engine in Noctivue.
- Combine the best aspects of Skia (rendering quality), wgpu
  (modern GPU API), and the lessons learned from generations 1-2.

The architectural contracts established in generations 1-2 (the ABI
boundary, the `DrawCommand` model, the retained tree, the event
taxonomy) will carry forward. The renderer changes; the UI model
does not.
