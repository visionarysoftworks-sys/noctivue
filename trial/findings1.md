# Missing Components: UI Engine and Custom Runtime Native

Audit date: 2026-12-15. Builds on `trial/FINDINGS.md` (2026-12-14).
Cross-referenced against the compiler, runtime-native, stdlib/gui,
libs/gui, and flagship/ source trees.

## Scope

This document catalogues every missing component that blocks two
initiatives:

1. **The cross-platform UI engine** — replacing GDI/softbuffer with
   Skia (interim) and eventually a Noctivue-native renderer.
2. **The custom runtime-native** — rewriting the Rust runtime in
   Noctivue so the SDK ships without a 2 GB Rust toolchain dependency.

The two initiatives share many blockers. Where a feature is needed by
both, it is listed once with both tags.

---

## A. Language features missing from the compiler

These are features the Noctivue compiler (`compiler/`) does not yet
support. Each entry names the AST/HIR/parser location where the gap
exists and which initiative it blocks.

### A1. Raw pointer types `*const T`, `*mut T`

- **Blocks:** Runtime, UI engine (GPU buffer interop)
- **Evidence:** `trial/probes/pointer_type.nv` → `expected type, found Star`
- **Location:** `ast::TypeExpr` has no pointer variant; `hir::types::Ty`
  has no pointer variant.
- **Required work:** Add `Pointer(Box<TypeExpr>, bool)` to `TypeExpr`
  (bool = mutable); add `RawPtr(Box<Ty>, bool)` to `Ty`; parser,
  resolver, typeck, Cranelift lowering, interpreter error path.

### A2. Address-of `&expr` / `&mut expr`

- **Blocks:** Runtime
- **Evidence:** `trial/probes/pointer_ops.nv` → `unrecognised character '&'`
- **Location:** `lexer/token.rs` has no `Ampersand` token.
- **Required work:** Lexer token, parser unary expression, AST
  `UnaryOp::AddrOf` / `AddrOfMut`, typeck, backends.

### A3. Dereference `*expr`

- **Blocks:** Runtime
- **Evidence:** No unary star in `ast::UnaryOp` (only `Neg`, `Not`,
  `Await`).
- **Required work:** `UnaryOp::Deref`, parser unary, typeck (result
  type = pointee), backends.

### A4. Pointer/integer casts (`as`)

- **Blocks:** Runtime
- **Evidence:** `trial/probes/cast.nv` → `expected expression, found As`
- **Required work:** Parser cast-expression level, `Expr::Cast` AST
  node, typeck cast rules (pointer↔integer, integer↔integer width),
  backends.
- **Status:** Cranelift and LLVM lower pointer↔integer casts; focused NIR
  coverage compiles Cranelift and verifies LLVM IR contains `ptrtoint` /
  `inttoptr`. Integer-width and float numeric casts are type-checked and run
  in the interpreter and NIR VM; Cranelift, LLVM, and WASM have backend
  regression coverage. WASM pointer casts remain unsupported because its
  value model has no native pointers.
- **Validation limitation:** LLVM native object/executable validation was not
  available because `clang` is not installed in this environment.

### A5. Bitwise operators `& | ^ ~ << >>`

- **Blocks:** Runtime, UI engine (color manipulation, flag masks)
- **Evidence:** No tokens in lexer; `ast::BinOp` has no bitwise
  variants.
- **Required work:** Lexer tokens (`Ampersand`, `Pipe`, `Caret`,
  `Tilde`, `ShiftLeft`, `ShiftRight`), `BinOp::BitAnd/BitOr/BitXor`,
  `UnaryOp::BitNot`, `BinOp::Shl/Shr`, typeck (integer operands
  only), interpreter, Cranelift lowering.
- **Status:** Lexer, parser, type checker, NIR, and NIR VM paths exist.
  Cranelift, LLVM, and WASM lowering is implemented; LLVM IR generation,
  Cranelift execution, and WASM execution have focused regression coverage.

### A6. `sizeof` / `alignof`

- **Blocks:** Runtime
- **Evidence:** Zero occurrences in compiler source.
- **Required work:** Typeck builtins or intrinsic functions, backends
  (Cranelift can query `TargetIsa` for type sizes).
- **Status:** Implemented as non-evaluating `sizeof(expr)` / `alignof(expr)`
  intrinsics in the type checker, NIR, interpreter, NIR VM, and Cranelift,
  LLVM, and WASM backends. Struct fields include target-layout padding.
- **Validation:** Compiler and interpreter suites pass; targeted layout
  smoke tests cover all three code-generation backends and the NIR VM.

### A7. Nullable pointer value (`null`)

- **Blocks:** Runtime
- **Evidence:** No null literal in `ast::Literal`.
- **Required work:** `Literal::Null`, typeck (null is assignable to
  any `*const T` / `*mut T`), backends.
- **Status:** Implemented null literals and match patterns through parsing,
  type checking, NIR, interpreter, VM, Cranelift, and LLVM. WASM explicitly
  rejects native raw-pointer values.
- **Validation:** `cargo test -p compiler` passes (302 tests across its
  unit and integration targets). The stdlib parse suite passes after
  renaming local variables that conflicted with the `null` keyword.

### A8. Mutable globals (`static`)

- **Blocks:** Runtime, UI engine (global theme, font cache)
- **Evidence:** `trial/probes/const_use.nv` → `unknown identifier 'LIMIT'`;
  no `Item::Static` in `ast::Item`.
- **Required work:** `Item::Static` AST node, parser, resolver (global
  scope), typeck (mutability), Cranelift (`.data` section), interpreter
  (global environment slot).
- **Status:** Mutable statics now have typed global lookup and assignment
  checks, persistent interpreter/VM state, and native runtime-backed
  load/store lowering. Repeated `+=` calls are covered by interpreter/VM
  differential and Cranelift executable regressions. Storage currently
  uses a word-value runtime registry rather than target `.data` globals;
  aggregate storage and WASM lowering remain unsupported. LLVM executable
  coverage is present but was skipped locally because Clang is unavailable,
  so LLVM runtime behavior still needs toolchain validation.

### A9. List append / push (language-level method)

- **Blocks:** UI engine (widget list manipulation)
- **Evidence:** `trial/probes/list_push.nv` → `list has no method 'push'`.
  The runtime has `noctivue_rt_list_append` and NIR has
  `Instr::ListAppend`, but the typeck method table does not expose
  `.push()` on list types.
- **Required work:** Typeck method resolution for `[T].push(value)` →
  `ListAppend` NIR instruction. The backend work already exists.
- **Status:** Implemented in the current compiler; `noct analyze --json
  trial/probes/list_push.nv` reports zero diagnostics.
- **Note:** `stdlib/gui/` works around this with
  `list_append_builtin(list, value)` — a compiler-recognized free
  function. The method syntax is ergonomic, not blocking.

### A10. Declarative native linking (`#[link(name = "...")]`)

- **Blocks:** Runtime
- **Evidence (original audit):** The parser accepted only `#[repr(C)]`.
- **Required work:** Parser attribute expansion, codegen link-argument
  emission, package shim integration.
- **Status:** Implemented for standalone imported `extern "C" fn`
  declarations: `#[link(name = "...")]` accepts plain library names and
  flows through type checking into the native build shim's
  `cargo:rustc-link-lib` directives for final native executable builds.
  Link attributes on other declarations, path-like names, and additional
  link metadata are rejected; `--emit-object` and `--emit-wasm` reject these
  attributes because those outputs do not consume native link metadata.
- **Validation:** `cargo test -p compiler` and
  `cargo test -p noct-cli --bin noct` pass. The native
  `native_build_links_library_declared_by_source_attribute` test passes,
  exercising a system library import end-to-end. Focused CLI tests verify
  emitted Cargo directives and reject object/WASM-only outputs.

### A11. Traits and `impl` method resolution

- **Blocks:** UI engine (extensible widget rendering, user-defined
  components)
- **Evidence:** `ast::TraitDecl` and `ast::ImplBlock` exist in the AST
  but FINDINGS.md lists trait resolution as P2 (#27). The renderer
  (`stdlib/gui/renderer.nv`) uses a monolithic `match` on `WidgetKind`
  (69 arms) because there is no trait dispatch.
- **Required work:** Resolver trait-impl matching, typeck method
  dispatch through trait vtables, Cranelift indirect-call lowering for
  trait methods.
- **Impact:** Without traits, every new widget kind requires modifying
  `renderer.nv`. User-defined widgets cannot participate in the
  rendering pipeline.
- **Status:** Partially implemented: trait and impl declarations are
  collected and signature-checked, and concrete receiver calls now use
  statically resolved direct calls with the receiver passed as a hidden
  first argument. Generic impls, trait objects/vtables, and indirect-call
  lowering remain unsupported; this does not yet enable user-defined
  widgets in the renderer.
- **Validation:** `cargo test -p compiler typeck_` passes (30 focused
  type-checker tests), and the focused `noct-cli` differential test passes
  for both the interpreter and NIR VM.

### A12. Closures capturing mutable state

- **Blocks:** UI engine (event handlers, reactive state)
- **Evidence:** `stdlib/gui/README.md` documents: "general closure
  captures and arbitrary application-state types are not supported
  yet." `application.nv`'s `run_with_handler` takes a named function
  `(GuiEvent, [Widget]) -> Result<[Widget], String>` — no captured
  state.
- **Current state:** `ast::ClosureExpr` exists; closures work for
  non-capturing lambdas. Capturing mutable variables from the
  enclosing scope is not implemented.
- **Required work:** Closure environment capture in the resolver,
  environment struct generation in typeck, heap-allocated closure
  objects in backends.
- **Impact:** Without capturing closures, UI event handlers must
  thread all application state through function parameters. This is
  the single largest ergonomic gap for UI development.
- **Status:** Capturing closures remain unsupported. Closure expressions
  are represented and type-checked, but capture environments and synthesized
  closure functions are not implemented.

### A13. Generics type inference

- **Blocks:** UI engine (generic containers, typed event handlers)
- **Evidence:** FINDINGS.md P2 #25. Generic params exist in AST
  (`GenericParam`) but monomorphization is not implemented.
- **Required work:** Typeck generic instantiation, monomorphization
  pass (or runtime dispatch), backend support.
- **Status:** Generic syntax and nominal type arguments exist, but generic
  inference, monomorphization, and specialized implementation instantiation
  are not implemented.

### A14. `defer` statement

- **Blocks:** Runtime (resource cleanup), UI engine (font/image
  release)
- **Evidence:** FINDINGS.md P1 #24. Reserved keyword, not implemented.
- **Required work:** Parser, AST `Stmt::Defer`, scope-exit insertion
  in lowering, backends.
- **Status:** Implemented for lexical fallthrough, `return`, `break`, and
  `continue`. NIR lowering emits deferred expressions in reverse
  registration order, including per-iteration cleanup on loop exits.
- **Validation:** The interpreter/NIR VM differential regression and a
  Cranelift native executable regression cover reverse order, function
  return, normal fallthrough, loop `break`, and loop `continue`.

### A15. Fixed-size arrays / byte buffers

- **Blocks:** Runtime
- **Evidence:** FINDINGS.md P1 #12.
- **Required work:** `TypeExpr::Array(Box<TypeExpr>, usize)`,
  `Ty::Array(Box<Ty>, usize)`, stack allocation in Cranelift.
- **Status:** Not implemented; lists are dynamically sized and there is no
  fixed-size array or stack-buffer representation.

### A16. Pointer arithmetic / slicing

- **Blocks:** Runtime
- **Evidence:** FINDINGS.md P1 #13.
- **Required work:** Typeck rules for `ptr + offset`, `ptr - ptr`,
  slice creation from pointer + length.
- **Status:** Not implemented; raw pointer types, address-taking,
  dereferencing, and casts exist, but pointer arithmetic and slicing do not.

### A17. Numeric casts and `Char` ↔ integer

- **Blocks:** Runtime, UI engine (color byte manipulation)
- **Evidence:** FINDINGS.md P1 #19.
- **Required work:** Subsumed by A4 (cast expressions) plus typeck
  rules for Char↔Int conversion.
- **Status:** Numeric casts and Char↔Int casts are type-checked and run in
  the interpreter and NIR VM; Cranelift, LLVM, and WASM have backend-level
  regression coverage. Integer-to-Char conversion traps for values that are
  not valid Unicode scalar values.

### A18. Process exit with a code

- **Blocks:** Runtime
- **Evidence:** FINDINGS.md P1 #21. `main` return value is ignored.
- **Required work:** Entry-point return-value propagation to
  `std::process::exit` in the native backend.
- **Status:** Native entry points and the interpreter propagate integer
  `main` results as process exit codes.
- **Validation:** Compiler suites pass, and one targeted CLI native-build
  test passes. The full native-build suite has not been rerun.

---

## B. Runtime-native components missing

These are capabilities the Rust `runtime-native` crate needs but does
not yet provide.

### B1. Written runtime ABI contract

- **Blocks:** Runtime
- **Evidence:** FINDINGS.md P0 #11. `runtime-native/src/lib.rs`
  exports the symbols; `compiler/src/backends/cranelift/abi.rs`
  mirrors them as string constants. But there is no machine-checked
  contract (a test that verifies every `abi.rs` constant has a
  matching `#[no_mangle]` export with the correct signature).
- **Required work:** A test in `runtime-native/tests/` that
  enumerates `abi.rs` constants and asserts each symbol exists with
  the expected signature.
- **Status:** Added an ABI contract integration test covering exported
  runtime symbols and signatures.
- **Validation:** `cargo test -p runtime-native` passes (52 unit tests,
  1 ABI integration test).

### B2. Memory management (strings and aggregates)

- **Blocks:** Runtime, UI engine (long-running GUI apps)
- **Evidence:** `runtime-native/src/lib.rs` module docs: "Headers and
  their byte buffers are currently never freed — a leak by design for
  Step 1."
- **Required work:** Reference counting or region-based deallocation
  for string headers and aggregate records. The managed-mode ARC
  instructions (`ArcRetain`, `ArcRelease`) exist in NIR but are not
  yet lowered to native code.
- **Status:** Partially implemented for machine-word payloads. The runtime
  allocates ARC headers and exports retain, load, and release helpers;
  Cranelift and LLVM lower allocation, retain, load, release, and identity
  operations. A native regression exercises load and shared identity across
  both available backends. This is not recursive ownership: aggregate
  fields, strings, and referenced allocations are not retained or freed,
  and weak/unowned operations remain unsupported natively.
- **Validation:** `cargo test -p runtime-native` passes, and
  `cargo test -p compiler --test llvm_smoke
  lowers_managed_arc_lifetime_operations_on_native_backends` passes.
  The native-build regression passes on available backends; LLVM native
  execution is skipped because `clang` is unavailable. LLVM IR assertions
  cover the ARC helper calls and pointer-payload conversion.

### B3. `noctivue_rt_string_push` UTF-8 correctness

- **Blocks:** Runtime
- **Evidence:** The function appends `c as u8`, truncating any
  character above U+00FF. This contradicts the UTF-8 string model.
- **Required work:** UTF-8 encode the character (up to 4 bytes)
  before appending.
- **Status:** Already implemented; `string_push` UTF-8 encodes Unicode
  scalar values before appending.

---

## C. UI engine components missing

These are subsystems the UI engine needs that do not exist in either
the Rust or Noctivue layers.

### C1. GPU-accelerated rendering backend

- **Blocks:** UI engine
- **Current state:** Windows uses GDI (`BeginPaint`/`FillRect`/
  `TextOutW`/GDI+). Linux/macOS/Android use softbuffer (CPU pixel
  buffer with per-pixel `blend_pixel`).
- **Decision:** Use Skia as the interim rendering backend. Skia
  provides GPU-accelerated 2D rendering (paths, text, anti-aliasing,
  compositing) across all target platforms. When the Noctivue language
  is capable, a custom Noctivue-native renderer will replace Skia.
- **Required work:** Integrate `skia-safe` (Rust bindings to Skia).
  Replace `gui_native.rs`'s `rasterize()` and `gui_windows.rs`'s
  `paint_window()` with Skia canvas operations. Skia handles GPU
  backend selection (Vulkan, Metal, D3D, OpenGL, CPU fallback)
  internally.
- **Status:** Skia is connected to Win32 and Winit paint paths, with
  per-window GPU surface ownership and teardown. The Windows GPU smoke
  test passes. Linux and Android compile paths are present, but live
  hardware/display validation remains outstanding. The non-`skia-gl`
  build remains the explicit CPU-rendering path; GPU initialization errors
  are surfaced rather than silently switching renderers.
- **Validation:** `cargo test -p runtime-native --features skia` passes;
  the ignored Windows GPU smoke test passes. Android packaging and
  device-level checks remain in progress.

### C2. Text shaping

- **Blocks:** UI engine (international text)
- **Current state:** fontdue rasterizes individual glyphs without
  contextual shaping. Arabic, Devanagari, and many other scripts
  render incorrectly.
- **Decision:** Use rustybuzz for shaping, with a custom layout
  engine for line breaking and paragraph layout.
- **Note:** If Skia is adopted (C1), Skia includes its own text
  shaping pipeline (HarfBuzz-based). The decision between rustybuzz
  and Skia's built-in shaping should be made during C1 integration.
  Using Skia's shaping avoids a redundant dependency.
- **Status:** Skia Paragraph shaping and metrics are available behind the
  opt-in `skia` feature, including multiline layout coverage. The live
  platform text renderers are not wired to this shaping path, so
  international text remains unshaped in the actual GUI.
- **Validation:** `cargo test -p runtime-native --features skia` passes.

### C3. Scrolling physics engine

- **Blocks:** UI engine
- **Current state:** No scrolling implementation exists. The
  `PointerWheel` event is delivered to Noctivue code but there is no
  velocity tracking, momentum, overscroll, or scroll chaining.
- **Required work:** Rust module in `runtime-native` implementing:
  velocity tracker (exponential moving average over input samples),
  momentum deceleration curve, overscroll spring physics, nested
  scroll chaining. Exposed as `extern "C"` functions.
  Noctivue-side `stdlib/gui/scroll.nv` module.
- **Status:** Already implemented in the current runtime-native/stdlib GUI
  code, including velocity, momentum, spring, and scroll chaining.
- **Validation:** `cargo test -p runtime-native gui_` passes (34 tests).

### C4. Animation system

- **Blocks:** UI engine
- **Current state:** `stdlib/gui/motion.nv` defines motion preferences
  and reduced-motion policy but no animation scheduling or
  interpolation.
- **Required work:** Rust-side animation scheduler (frame-
  synchronized tick, easing functions, property interpolation).
  Noctivue-side animation API in `stdlib/gui/motion.nv`.
- **Status:** Animation scheduling and motion APIs are already implemented.
- **Validation:** Covered by the runtime GUI tests.

### C5. Multi-window support

- **Blocks:** UI engine
- **Current state:** Both `gui_windows.rs` and `gui_native.rs` use a
  global singleton (`static WINDOW` / `thread_local WINDOW`). Only
  one window per process.
- **Required work:** Replace the singleton with a window registry
  keyed by window ID. Update the `extern "C"` ABI to accept a window
  handle parameter. Update `stdlib/gui/application.nv` to support
  multiple windows.
- **Status:** Implemented across the Win32 and Winit backends. Handle-based
  lifecycle APIs route drawing, resources, controls, events, and teardown
  to per-window state; Winit uses a shared event loop and Win32 avoids
  thread-wide shutdown while other windows remain open. The legacy
  singleton API remains available for compatibility. Live Winit desktop
  validation is still blocked by the lack of a Linux display.

### C6. Accessibility platform bridges

- **Blocks:** UI engine
- **Current state:** `stdlib/gui/accessibility.nv` defines focus
  targets, preferences, and the native tree ABI. The web backend maps
  roles to ARIA; native providers consume the same registered tree.
- **Required work:**
  - Windows: UI Automation provider (IAccessible2 or UIA)
  - Linux: AT-SPI bridge
  - Android: AccessibilityService integration
  - Web (DOM mode): ARIA attributes (generated from roles)
- **Status:** Web ARIA mapping, Linux AT-SPI through AccessKit/Winit, and
  a feature-gated Windows UI Automation provider are implemented. The
  Windows/Linux providers map retained roles, state, focus, actions, and
  editable values while suppressing password values. Android now has a
  Java virtual-node accessibility provider backed by the native tree/action
  bridge. Java compilation and dex generation pass; APK packaging and live
  TalkBack/device validation remain outstanding because no Android device
  is currently attached.

### C7. Web target

- **Blocks:** UI engine
- **Current state:** `examples/ui_m2/web/` contains a limited
  WASM-to-semantic-HTML proof of concept. No production web target.
- **Decision:** DOM-based rendering for web (primary). Canvas/WebGPU
  as an opt-in pixel-perfect mode.
- **Required work:**
  - Widget tree → semantic HTML translation
  - CSS generation from `stdlib/gui/design.nv` tokens
  - DOM event → Noctivue `GuiEvent` translation
  - ARIA attributes from `AccessibilityRole`
- **Status:** The browser host translates button `click` events to the
  existing native event code for `ControlActivated`; the Noctivue callback
  decodes it through `events.decode_native_event` and applies widget
  interaction updates. Enter activation is covered end-to-end through the
  browser's synthesized click. Other DOM event payloads, generic widget-tree
  rendering, and design-token CSS generation remain incomplete.
- **Validation:** `target\debug\noct.exe build
  examples\ui_m2\lib\browser.nv --backend wasm
  --emit-wasm=target\ui-m2-browser.wasm` passes;
  `node examples\ui_m2\web\tests\browser.cjs
  target\ui-m2-browser.wasm` passes; and
  `node --check examples\ui_m2\web\host.mjs` passes. General text-bearing
  event exports are limited because the compiler rejects `String`
  parameters in exported C ABIs; generic application event dispatch
  callbacks also have an unsupported WASM signature.

### C8. Sub-pixel coordinate support for animation and scrolling

- **Blocks:** UI engine (smooth scrolling, animation)
- **Current state:** All coordinates are `Int` (i64) throughout
  `stdlib/gui/`. No fractional pixel support.
- **Decision:** Keep integer coordinates for layout (deterministic,
  no accumulation errors). Add `Float`-based scroll offset and
  animation offset at the rendering layer only. The Rust backend
  applies the fractional translation before rasterization.
- **Required work:** New `extern "C"` functions that accept `f64`
  scroll/animation offsets. The Noctivue `DrawCommand` list stays
  integer; the Rust renderer applies the offset during GPU
  submission.
- **Status:** Integrated through exported render-offset ABI functions and
  applied by the native renderers without changing layout geometry.
  Fractional translation and damage-bound behavior have runtime tests.

---

## D. Existing components that are complete and should be preserved

These are NOT missing. They are listed to prevent accidental
reimplementation.

| Component | Location | Status |
| --- | --- | --- |
| Event taxonomy (24 event types) | `stdlib/gui/events.nv` | Complete, tested |
| Native event decoding | `stdlib/gui/events.nv` `decode_native_event` | Complete |
| Canvas draw commands | `stdlib/gui/canvas.nv` | Complete |
| Checked geometry arithmetic | `stdlib/gui/geometry.nv` | Complete |
| Box constraints and flex sizing | `stdlib/gui/layout.nv` | Complete |
| Hit testing | `stdlib/gui/hit_test.nv` | Complete |
| Widget catalog (69 kinds) | `stdlib/gui/widget.nv` | Complete |
| Accessibility roles (21 roles) | `stdlib/gui/widget.nv` | Complete |
| Widget builder API | `stdlib/gui/widget.nv` `with_*` functions | Complete |
| Design tokens (light/dark) | `stdlib/gui/design.nv` | Complete |
| Widget renderer | `stdlib/gui/renderer.nv` | Complete |
| Retained tree with damage tracking | `stdlib/gui/retained.nv` | Complete |
| Frame lifecycle state machine | `stdlib/gui/pipeline.nv` | Complete |
| Draw batch keys | `stdlib/gui/pipeline.nv` | Complete |
| Application lifecycle | `stdlib/gui/application.nv` | Complete |
| Button state machine | `stdlib/gui/controls.nv` | Complete |
| Toggle state machine | `stdlib/gui/controls.nv` | Complete |
| Text input state | `stdlib/gui/controls.nv` | Complete |
| Modal state | `stdlib/gui/controls.nv` | Complete |
| Tab focus traversal | `stdlib/gui/controls.nv` | Complete |
| Navigation state | `stdlib/gui/navigation.nv` | Complete |
| Form validation | `stdlib/gui/forms.nv` | Complete |
| Motion preferences | `stdlib/gui/motion.nv` | Complete |
| UI facade package | `stdlib/packages/ui/` | Complete |
| Button feature library | `libs/gui/button/` | Complete |
| Menu feature library | `libs/gui/menus/` | Complete |
| DPI scaling (logical↔physical) | `gui_windows.rs`, `gui_native.rs` | Complete |
| Per-monitor DPI change handling | `gui_windows.rs` `WM_DPICHANGED` | Complete |
| IME composition support | Both backends | Complete |
| Surrogate pair handling | `gui_windows.rs` `WM_CHAR` | Complete |
| Bundled asset path resolution | Both backends | Complete |
| Font loading (system + bundled) | Both backends | Complete |
| Image loading (BMP/PNG/JPEG/GIF/TIFF) | Both backends | Complete |
| Android NativeActivity lifecycle | `gui_native.rs` | Experimental |
| Android Choreographer integration | `gui_native.rs` | Experimental |
| Android asset materialization | `gui_native.rs` | Experimental |

---

## E. Resolved decisions

These decisions were open in the first investigation and are now
closed.

| Decision | Resolution | Rationale |
| --- | --- | --- |
| Rendering technology | Skia (interim); Noctivue-native (long-term) | Skia provides complete 2D rendering with GPU acceleration across all platforms. Eliminates months of building a 2D renderer on top of wgpu. The long-term plan is a Noctivue-native renderer that combines the best aspects of all technologies. |
| Text engine | Skia's built-in HarfBuzz (interim); rustybuzz + custom layout (long-term) | If Skia is the renderer, using its text pipeline avoids a redundant shaping dependency. When the Noctivue-native renderer replaces Skia, rustybuzz + custom layout takes over. |
| Web target | DOM-based (primary); Canvas/WebGPU (opt-in) | DOM gives accessibility, text selection, find-in-page, and native browser input for free. Canvas mode is available for pixel-perfect rendering when applications opt in. |
| Coordinate system | Integer for layout; float offset at render layer | Integers prevent accumulation errors in layout. Float offsets enable smooth scrolling and animation without changing the Noctivue-layer API. |
| Retained vs immediate mode | Retained (keep existing) | `stdlib/gui/retained.nv` already implements a retained tree with damage tracking. Discarding it would waste working code. |
| Scene graph representation | Flat `[DrawCommand]` list (keep existing) | The retained tree produces a flat command list. The rendering backend can batch this efficiently. Partial GPU updates are a future optimization. |
| Threading model | Single-threaded (initial) | The existing event loop is synchronous. Multi-threaded rendering can be added later without changing the Noctivue API. |
| Resource ownership | ID-based (keep existing) | Font and image resources are identified by `Int32` IDs. The Rust backend owns the handles. Compatible with `extern "C"` ABI. `defer` will eventually enable automatic cleanup. |
| Multi-window | Design for it now; implement later | The rendering backend trait should accept a window handle from day one, even if only one window is created initially. |
| Existing ABI | Migrate to a better ABI if achievable | If Skia integration enables a faster, lower-memory ABI, migrate. Otherwise preserve the existing `noctivue_gui_*` functions. |
| First-class platforms | Linux, Windows, Android, Web | macOS deferred until hardware is available for testing. |

---

## F. Priority ordering

For the **custom runtime-native** (the immediate goal):

1. A1 (raw pointers) — everything else depends on this
2. A2 + A3 (address-of + dereference) — pointer operations
3. A5 (bitwise operators) — alignment, flags, masks
4. A4 + A17 (casts) — pointer↔integer, char↔integer
5. A6 (sizeof/alignof) — allocation sizing
6. A7 (null) — optional pointers
7. A8 (statics) — allocator state, cached handles
8. A10 (link attributes) — binding OS libraries
9. A15 (fixed-size arrays) — stack buffers
10. A16 (pointer arithmetic) — buffer walking
11. A18 (process exit code) — runtime exit path
12. B1 (ABI contract test) — prevents drift
13. B3 (string_push fix) — correctness

For the **UI engine** (after Skia integration):

1. C1 (Skia backend) — replaces GDI/softbuffer
2. C3 (scroll physics) — fluid interaction
3. C4 (animation) — motion and transitions
4. C8 (sub-pixel offsets) — smooth scrolling
5. A12 (capturing closures) — ergonomic event handlers
6. A11 (traits) — extensible widget rendering
7. C5 (multi-window) — desktop applications
8. C7 (web target) — browser deployment
9. C6 (accessibility bridges) — assistive technology
10. A13 (generics) — typed containers
11. A14 (defer) — automatic resource cleanup

---

## Closed questions (resolved 2026-12-15)

- **Text shaping during the Skia interim:** Use Skia's HarfBuzz-based
  text shaping and paragraph layout. Do not integrate rustybuzz
  alongside it. rustybuzz is reserved for the Noctivue-native
  renderer (generation 3).
- **GPU abstraction for the Noctivue-native renderer:** Build a
  Noctivue-owned GPU abstraction rather than permanently binding the
  renderer to wgpu or directly to a single graphics API. The
  abstraction will target Vulkan, Metal, D3D, OpenGL, and WebGPU
  through a unified Noctivue-native interface.
- **ABI migration:** Do not migrate the ABI just because Skia is
  being introduced. The existing `noctivue_gui_*` extern "C"
  functions remain the contract. Skia is integrated behind them.

---

## G. Follow-up backlog after the runtime ABI and UI engine

The items in this section are deferred until the native runtime ABI
milestone and the UI engine have both met their exit criteria. The
reports below are review findings and design proposals; unverified
runtime claims must be reproduced before assigning a root cause.

### G1. Cross-backend correctness and release gate

Implemented and pushed in `e811b09`:

- `Int` arithmetic wraps at 64 bits; the overflow probe now agrees across
  interpreter, NIR VM, and native execution.
- `assert` succeeds consistently and a failed assertion stops execution
  across all three backends.
- Out-of-bounds indexing fails in the interpreter and NIR VM; native
  bounds-trap coverage remains in the native-build tests.
- Misspelled PascalCase enum arms and invalid explicit variant patterns
  are diagnosed; payload arity is checked.
- Unsupported interpreter extern calls and unknown runtime calls fail
  explicitly. User-defined `run` functions take precedence over the
  builtin, including when used in a `match`.

The regression tests are present and the full differential suite passes.
A standalone `differential-release-gate` job now runs the full suite on every
push and pull request. The job fails the workflow on any differential failure,
separate from the broader package/reproducibility step.

### G2. Diagnostics for compiler and AI users

- The reproduced missing-parameter-type case now emits one diagnostic,
  avoids the false `expected 0 arguments` cascade, and suggests an
  explicit type. Exact duplicate diagnostics merge without discarding a
  suggested fix.
- Missing closing `)`, `]`, or `}` diagnostics now carry an insertion fix.
  The parser regression confirms one root-cause diagnostic and no cascade.
- Unknown local identifiers now get a replacement only when exactly one
  in-scope name is one edit away; equally close candidates deliberately
  produce no automatic fix. Interpreter/VM CLI regressions verify the
  structured suggestion is visible in JSON and the error remains singular.
- This is targeted cleanup, not a claim that every diagnostic class has a
  safe automatic fix.

### G3. Runtime reliability investigations

- Multi-statement SQLite transactions no longer hold a process-wide
  mutex while waiting on SQLite. A competing `BEGIN IMMEDIATE` regression
  verifies that the active transaction can commit promptly; both
  interpreter and NIR VM use SQLite busy timeouts for contention.
- Finished HTTP connection handles are reaped during long-lived serves,
  preventing the server's handle vector from growing with every request.
  A 16-client × 128-request, two-cycle HTTP load test passed (4,096 requests,
  120.71 seconds). Windows samples showed a 52.29 MiB working-set peak,
  falling to 23.35 MiB after cycle one and 23.77 MiB after cycle two;
  private bytes fell from 21.42 MiB to 18.04 MiB between quiet points.
  Handles settled at 78 and threads at 7/6 after the cycles, and live worker
  and database connection counters returned to zero. This did not reproduce
  monotonic growth. Heap tracing was unavailable (WPR access denied and WPA
  unavailable), so retained allocations remain unconfirmed and no
  HTTP-server memory fix was made.
- The `run`/`match` interaction is fixed and covered by an interpreter
  regression.

### Confirmed reviewer follow-up validation (2026-12-18)

- `cargo test -p compiler` — passed.
- `cargo test -p noct-cli --test differential -- --test-threads=1` — passed,
  37 tests.
- `cargo test --test http_load -- --exact load_crud_16x128_two_cycles --nocapture --test-threads=1`
  — passed, both load cycles; 120.36 seconds.
- `rustfmt --edition 2021 --check compiler\src\parser\grammar.rs compiler\src\parser\tests.rs compiler\src\typeck\tests.rs`
  — passed.
- `cargo fmt --all -- --check` — not clean because the repository has
  pre-existing formatting differences in unrelated files and unchanged
  portions of the touched compiler/test files; no broad formatting sweep was
  applied.

### G4. Core language coverage and surface syntax

- Revisit list `push`, `map`/`filter`, common string methods,
  `match` expressions, and `impl`/trait methods. Cross-reference
  existing items such as A9 and A11 to avoid duplicate work.
- Choose one canonical syntax for examples and marketing materials.
  Reconcile the reported `->`, atom, and untyped-parameter examples
  with the implemented `:` bodies, enum forms, and typed parameters;
  publish only examples that compile.

### G5. Product directions proposed with the investor

- **State as a language construct:** one versioned state model for
  reactive updates, undo, snapshots, hot reload, and replay.
- **Replayable concurrency:** deterministic scheduler execution and
  reproducible concurrent tests driven by a seed.
- **Gradual memory model:** begin with managed code and allow ownership
  guarantees on performance-sensitive paths.
- **Errors with a trail:** preserve propagation context through `?`
  using the existing docket format.

These are proposals for evaluation after the two current initiatives,
not commitments to a specific implementation or syntax.
