# TOOLCHAIN.md — Toolchain & Package Manager

**Status:** "One official X" principles Confirmed; exact command
surfaces and manifest format Proposed.

## 1. Principle: One of Everything

To avoid the ecosystem fragmentation seen in languages with multiple
competing formatters/build tools/package managers, Noctivue ships
**one** official formatter, **one** official package manager, **one**
official LSP, and **one** official lockfile format (ADR-010, Principle 9).

## 2. `noct` CLI (Proposed command surface)

```text
noct create     scaffold a new package
noct add        add a dependency
noct get        fetch the whole locked dependency closure (the `pub get`
                analogue; `path` sources are skipped, already-present
                packages are verified and not refetched)
noct clean      reclaim workspace artifacts and legacy local caches;
                global caches are opt-in (--deps, --build-cache)
noct audit       show dependency trust rows (tiers + signers, no vuln DB yet);
                 --require-signed [--trusted-keys <file>] is the M5 CI gate
noct build      compile the current package
noct run        build and execute
noct dev        (planned) watch, build, launch, and restart on change
noct test       run the test suite
noct fmt        run the official formatter
noct lint       run the official linter
noct doc        generate documentation from doc comments
noct publish    publish to the package registry
noct repl       interactive evaluation on the interpreter (M6; :help inside)
noct cxx-shim   generate a C-ABI wrapper from explicit C++ bindings (M6)
```

Script mode needs no command and no scaffolding: `noct run file.nv` executes
a single file directly, which is the M6 "one-off script" criterion already
satisfied by the M0 CLI. The REPL retains declarations and `let`/`var`
bindings across prompts; each prompt executes only its new entry body.
Retained declaration source is re-typechecked to provide compiler context,
but prior declaration bodies are not run again. Runtime failures leave
session bindings and declarations unchanged; compile failures happen before
the interpreter runs. Redeclaring a function updates the session definition.
`:clear` discards declarations, bindings, and interpreter state.
Rollback applies to interpreter-managed session state; external effects
already performed (such as printed output or filesystem, network, and SQL
writes) cannot be undone.

At a generated project root, `noct run` and other single-source commands
default to `lib/main.nv`; an explicit file path overrides that entry point.
Outside a project, `noct run` retains the single-file `main.nv` default.
`noct test` continues to discover `tests/**/*.nv`, and `noct fmt` with no
file arguments remains a stdin formatter for piping.

### 2.2 Bare-metal object profile (limited v1)

`noct build <file.nv> --emit-object --freestanding
--target x86_64-unknown-none` emits an ELF relocatable object using
Cranelift. It does not link an executable or supply startup code; the
consumer must provide the platform entry/startup path and call the exported
`noctivue_main` symbol. The profile does not link `runtime-native` and
declares no Noctivue runtime imports.

The accepted subset is deliberately conservative: native-mode `Int`,
`Bool`, and `Unit`; integer add/subtract/multiply/negation; scalar
comparisons; internal function calls; local variables; and control flow
including branches and loops. Managed values, aggregates, strings, external
functions, division/remainder, traps, I/O, allocation, and other
runtime-dependent operations are rejected with a build error. This profile
is object emission only and currently supports only the target shown above;
it does not claim general embedded-target support or guarantee that arbitrary
Noctivue programs are freestanding.

AI-facing extensions to this surface are specified separately in
AI_TOOLING.md (`--json` flags on diagnostics/ast/etc.), since these are a
cross-cutting concern rather than a single command.

### 2.1 Creating a package

Project names use lowercase `snake_case` (for example, `hello_world`);
uppercase letters, hyphens, and reserved names are rejected. Create a
project with `noct create hello_world`. Add `--template ci` to generate
a GitHub Actions workflow for the standalone package. That workflow checks
out the Noctivue toolchain and runs `noct fmt`, `noct lint`, `noct test`,
and `noct run`; a generated package is not itself a Cargo workspace.

### Multi-package workspaces

A workspace uses a virtual root manifest named `nestpkg.workspace`; each
listed member retains its own `nestpkg.nvpm`. Member paths are explicit,
relative directories (no globs or parent-directory traversal):

```text
workspace:
    members:
        - apps/server
        - libs/shared
    dependencies:
        serde: 1.2.0
        ui:
            version: =0.3.0
            path: libs/ui
```

The root has no `nestpkg.nvpm`; one `nestpkg.lock` at the root covers all
members. Members may inherit root dependency entries without repeating
versions:

```text
dependencies:
    serde:
        workspace: true
    ui:
        workspace: true
```

This uses the existing indented manifest syntax; `workspace: true` must be
the only member-local field for that dependency. Workspace path dependencies
are written relative to the workspace root and expanded relative to each
member. A dependency name must use one source and trust tier across the
workspace; registry requirements are resolved together, and conflicting
requirements fail instead of producing a partial lock.

At the root, `noct build` builds every member in dependency-first order;
`--workspace` makes that intent explicit, `--exclude <name>` omits members,
and `--package <name>` builds just one. `noct test` runs members in the same
topological order (including path-based dev dependencies), with the same
selection flags. `noct run` still requires `--package <name>` because only
one entry point can run; a missing or invalid name lists available members.
`noct add --package <name> ...` selects the member whose manifest is updated.
From a member directory, `build`, `run`, `test`, and `add` remain
member-scoped and use the shared root lockfile. `noct check` validates all
workspace manifests, path dependencies, and lock consistency in metadata-only
mode; it never fetches packages or reads the package store. A standalone
package continues to use its existing local manifest and lockfile.

### 2.4 Build artifact layout

Default `noct build` outputs are isolated beneath the owning package or
workspace root:

```text
.noct/artifacts/<debug|release>/<target>/<backend>/<product>/<package>/<file>
```

For example, `noct build --emit-nir` writes
`.noct/artifacts/debug/target-independent/nir/ir/<package>/<entry>.nvir`;
a native executable uses the `host/<backend>/executable` branch, and
WASM/object outputs use their target, backend, and product branches.
Workspace members share the workspace root but retain package-specific
directories. `--release` never overwrites debug output. Explicit `-o` or
`--emit-...=<path>` values remain user-controlled destinations; multi-member
workspace builds reject a shared explicit destination.

`noct clean` removes the workspace's `.noct/artifacts/` tree and legacy
`.noct/cache/` / `.noct/packages/` directories. It preserves manifests,
lockfiles, sources, `vendor/`, and `.noct/` itself. The shared dependency
store is removed only with `--deps`; the shared native Cargo target cache is
removed only with `--build-cache`. `NOCT_BUILD_CACHE` overrides the native
cache location (default: `<system-temp>/noctivue-target-cache`), so cleanup
uses the same configured path as native builds. Use `--dry-run` to inspect
exact targets and sizes before removal.

### 2.5 Shared build graph and framework lifecycle

The first shared graph is implemented for `noct build`. It is a deterministic
DAG of package build actions, not a second language frontend or a
framework-specific compiler path. Workspace builds include the selected
members' in-workspace path-dependency closure; standalone builds use the same
single-node scheduler. Each package action currently wraps the existing
sequential compiler/link pipeline rather than exposing separate frontend,
NIR, and backend nodes.

The graph hashes package inputs, build arguments, relevant tool environment
and versions, the running `noct` executable, and `runtime-native` sources.
Workspace nodes also include the workspace manifest and lockfile, and
dependency output signatures contribute to dependent nodes' keys. Cache
records live under `.noct/artifacts/.build-graph/`. A cache hit requires every
recorded output to remain within the owning project and match its recorded
content hash; missing or changed outputs rebuild the node. Outputs outside the
project artifact root and actions that report no output are not cached.
Independent nodes continue after an action fails; dependents are reported as
blocked. `noct clean` removes graph records with the rest of `.noct/artifacts/`.

The broader shared lifecycle remains the design target:

1. Discover the package/workspace and selected entry points.
2. Normalize the request and validate target/backend/framework capabilities
   before writing outputs.
3. Resolve and verify the locked dependency graph and required platform tools.
4. Build dependency-first package actions. Fine-grained compiler nodes for
   frontend, NIR, and backend output are future work.
5. Run declared framework nodes for generated bindings, resources, and
   platform renderer integration; ordinary non-UI products omit this stage.
6. Link or assemble the target product, validate it, and place the completed
   output in the artifact tree.
7. For run/dev commands, launch the validated product. `noct dev` remains
   planned: it will watch graph inputs, rebuild invalidated nodes, and restart
   the process or refresh the browser, not preserve state through hot reload.

Keep the existing artifact prefix and product/package isolation:

```text
.noct/artifacts/<debug|release>/<target>/<backend>/<product>/<package>/
```

Non-UI product paths remain unchanged. UI products use distinct product IDs
(`ui-windows`, `ui-browser`, `ui-android`) and may contain `plan/`,
`intermediate/`, `generated/`, and `bundle/` subdirectories. For example:

```text
.noct/artifacts/debug/x86_64-pc-windows-msvc/cranelift/ui-windows/app/
    plan/
    intermediate/
    generated/
    bundle/
```

Each target has its own output subtree; a multi-target release bundle is an
aggregation node that depends on those target-specific outputs. Debug and
release remain disjoint. Build intermediates are disposable workspace
artifacts; reusable compiler/tool outputs belong in the configured build
cache, never in the published bundle. Framework/renderer nodes, UI product
IDs, atomic output placement, and the `noct dev` lifecycle remain unimplemented.

### 2.3 Experimental C++ shim (M6)

`noct cxx-shim bindings.json --out-dir generated` validates the
version-1 JSON binding description and emits a C++ wrapper plus matching
Noctivue `extern "C"` declarations. For a `cxx-shim` package, `noct build`
consumes `descriptor.bindings` and the explicitly declared C++ `build.inputs`,
generates the declarations before type checking, compiles the wrapper and
those sources with a C++17 compiler, and links them with the executable.
Set `CXX` to select the compiler; no package command or implicit source
discovery is run. `c-shim` packages link the selected prebuilt target artifact
and may declare named runtime sidecars, which are copied next to the executable
with an executable-relative loader path where supported. See FFI.md §9 and
the M7 integration contract for the scalar boundary and package schema.

The command summary above is intentionally brief. Current artifact paths
and `noct clean` ownership boundaries are specified in §2.4; dependency
store and build-fetch behavior are specified in §3.


## 3. Package Manager

- **Manifest format:** Decided (ADR-017) — a file named
  **`nestpkg.nvpm`** in a custom Noctivue-flavored declarative syntax
  (colon blocks + significant indentation), read by a dedicated parser
  in `noct-cli` (not the full compiler frontend). Closes the former
  Open question (TOML-like vs. `.nv`-native).
- **Lockfile:** one canonical, checked-in lockfile format, generated by
  `noct add`/`noct build`, ensuring reproducible builds. Named
  **`nestpkg.lock`** (ADR-017); format decided alongside the manifest
  parser.
- **Versioning:** semantic versioning (SemVer) for published packages.
- **Resolution:** standard SemVer-range dependency resolution;
  implemented (Phase 4) as highest-satisfying-version over the
  closure by fixpoint against a file-backed index (`registry.rs`;
  the HTTP index API stays deferred, as does the algorithm-choice
  review — see ADR-017's amendment).
- **Integrity & signing:** package integrity hashes are required before
  any public registry launch; package **signing** is required before
  public registry launch (not merely "eventually") per the design
  brief — this is a security-relevant precondition on the registry
  going live, not a nice-to-have.
- **Public third-party registry:** community packages will be published to
  the Noctivue registry at **https://github.com/noctivue-language/registry**.
  That repository is the designated publication target for third-party
  libraries; it is not a live service yet. `noct publish` validates locally
  (`--dry-run`) and real publication stays refused until the signing and
  integrity preconditions above are met, and there is still no default
  registry — `--index <dir>` is what enables fetching today (see the
  2026-09-26 amendment at the end of this section). `stdlib/` and `libs/`
  in this repository are in-tree foundation/example packages, not registry
  publications. In an installed SDK, the stdlib root is
  `<sdk>/lib/noctivue/stdlib` (beside `bin/noct` via `../lib/noctivue/stdlib`);
  built-in package barrels are installed at
  `stdlib/packages/<name>/lib/main.nv`. Source-checkout builds resolve
  packages from `libs/<name>/lib/` as a development fallback. `import @ui`
  selects that built-in namespace directly and never requires a manifest
  dependency; the package's `main.nv` is its public API barrel. A separate
  SDK-owned catalog of supported built-in packages is planned, but does not
  exist yet; its scope and open design questions are recorded in
  MODULES.md §4.
- **Dependency trust tier (M7, ADR-015):** every dependency entry
  declares one of `native` / `c-shim` / `cxx-shim` / `wasm-component` /
  `foreign-runtime`. This is required, not inferred, so `noct audit`
  and the registry UI can surface it without re-deriving it — a
  dependency's tier is a fact about how it was integrated, not
  something to guess from its source. `foreign-runtime` dependencies
  are excluded from the default signing/audit trust granted to the
  other four tiers and must be individually opted into; they are not
  eligible to be pulled in transitively without the top-level project
  also declaring that opt-in.
- **Native shim package execution:** `integration.artifacts` maps target
  triples (or `any`) to package-relative link artifacts, optional SHA-256
  digests, and optional `runtime` sidecars keyed by their executable-side
  filenames. `noct build` prefers the exact host triple, then `any`; it
  validates package containment and declared hashes before linking or
  copying. C++ shim packages additionally name a bindings JSON descriptor
  and explicit C++ source inputs under `build.kind: cxx-shim`. Arbitrary
  build commands remain unrepresentable and are never run.
- **Dependency content store (implemented):** derived lives with the
  project, fetched lives global, and the lock is the mapping between
  them. `nestpkg.lock` (root), `.noct/artifacts/` build outputs, and
  resolution metadata stay in-tree; tarball bytes and
  unpacked sources graduate to a global content-addressed store
  (`~/.noctivue`, XDG-aware, `NOCT_STORE` override) keyed by the
  `content: sha256:…` hashes the lock already records. Both halves
  are kept — archive (unit of verification and transfer) and
  extracted tree (unit of compilation) — shared across projects
  instead of duplicated per project. Archives hash once at fetch;
  trees unpack atomically and read-only. `--frozen` requires a current lock
  and prevents fetching or re-resolution; a build may still read and verify
  locked store trees needed for its declared inputs. `vendor/` remains the
  committed offline escape hatch.

**Amendment 2026-09-26 — the content-store move landed.** The global content-addressed
store is implemented and is the standing layout. What shipped:

- **Root.** `NOCT_STORE` if set, else the per-OS *data* home,
  mirroring `registry::key_dir`'s per-OS split: `%APPDATA%\noctivue`
  (else `%USERPROFILE%\.noctivue`) on Windows,
  `~/Library/Application Support/noctivue` on macOS, and
  `$XDG_DATA_HOME/noctivue` (else `~/.local/share/noctivue`) on Linux
  and other Unixes. This supersedes the "Until the move, in-tree
  `.noct/cache/` + `.noct/packages/` is the standing layout" clause
  above: fetched content no longer lives in the project at all.
- **Layout.** `archives/<sha256>.pkg` (the archive, hashed once at
  fetch), `trees/<sha256>/` (the extracted tree, read-only and placed
  atomically), `index/<sha256>.record` (the store's own record of that
  tree's hash), and `points/<name>-<version>.point` (one line naming
  the tree path, which is how a hash-keyed store is still found by
  *name*). ADR-026 sketched `store/sha256/<ab>/<cdef…>/` plus a
  parallel `extracted/`; the flat names above are what shipped, under
  the same root, and prefix-sharding is deferred until a store actually
  needs it.
- **Trust root for the tree.** The lockfile format did **not** change
  (no new fields): it records one hash per package, the archive's. So
  the store's own `index/<sha256>.record` is the trust root for the
  extracted tree — written at unpack, from bytes already verified
  against the lock, and re-checked by the build before it compiles from
  the tree. This closes the hole the store exists to fix: a
  hand-edited extracted tree used to compile and ship.
- **Verification cost, measured (release build, Windows, warm page
  cache; a fixture tree of N files, mean of 20–50 runs):**

  | tree | old gate (archive read + SHA, per build) | new warm gate (fingerprint walk) | ratio |
  |------|------------------------------------------|----------------------------------|-------|
  | 10 files / 20 KiB   | 0.40 ms | 0.66 ms | **0.6x (slower)** |
  | 20 files / 81 KiB   | 1.27 ms | 0.60 ms | 2.1x |
  | 40 files / 162 KiB  | 1.90 ms | 1.03 ms | 1.8x |
  | 200 files / 3.1 MiB | 38.1 ms | 1.94 ms | 19.7x |
  | 500 files / 15.6 MiB| 178 ms  | 4.30 ms | 41x |

  The warm path is a **stat walk, not a byte re-hash**: a fingerprint
  over `(relative path, length, mtime)` recorded beside the tree hash,
  compared on every build. It beats the old per-build archive hash
  above ~20 files / ~100 KiB and loses below it — for a trivial
  single-file package the warm gate is ~0.3 ms *slower* per build, and
  that is the honest crossover, not a win everywhere. The cold path
  (a moved mtime forces the full content hash) costs 1.6–2.6x the old
  gate, because N per-file opens are not one big read. In-process
  repeats are memoized, so `noct test`'s per-file gates pay the walk
  once, not N times. First implementation of the walk re-queried every
  file with `fs::metadata` and was ~10x slower than the numbers above;
  scan-time `DirEntry` metadata is what makes the walk cheap.
  `NOCT_STORE_REVERIFY=1` forces the full content hash on every check,
  and `NOCT_STORE_TRACE=1` prints the counters
  (`archives=… trees=… fingerprints=… memo-hits=…`) so the claim is
  measurable rather than asserted.
- **Read-only is a deterrent, not a boundary.** Extracted trees land
  read-only (the read-only file attribute on Windows, write bits
  dropped elsewhere). Anything that can write to the store can also
  rewrite the record the hash is compared against, so the hash is the
  check and read-only only makes an accidental edit fail loudly.
  Filesystem permissions are the real boundary, and they are the
  operator's call. ADR-026's "never a per-build re-hash" is amended
  accordingly: there is no per-build re-hash of the *archive*; the
  *tree* is verified per build against the store's record.
- **Migration, chosen and documented.** A project that still has
  in-tree `.noct/cache/` + `.noct/packages/` builds: those directories
  are **ignored and refetched** into the store through the normal
  verified path (`noct get`, or a build's auto-fetch). They are never
  *read* — silently trusting an unverified in-tree tree is the exact
  bug this change closes — and `noct clean` reclaims them. Adopting the
  legacy bytes "with verification" was the alternative and was rejected:
  it is a second route into the store that skips the index, and with it
  the signature re-check, contradicting the one-fetch-path rule. The
  cost is one `noct get` per machine; a project that cannot reach an
  index keeps building from `vendor/`, which needs neither.
- **Builds may fetch; they may never re-resolve.** `noct build`/`run`/
  `test` share the package gate: a stale or missing lock is an error
  pointing at `noct add` (fetching fills the store *from* the lock; it
  never edits it), while a locked dependency the store cannot serve is
  fetched on the spot through the same verified path as `noct get`,
  announced on stderr. `--frozen` (no resolution or fetch) and the new
  `--offline` are hard opt-outs, and `--index <dir>` is what enables
  the auto-fetch (there is still no default registry).
- **`noct clean` separates local outputs from shared caches.** By
  default it removes `.noct/artifacts/` and the legacy in-tree dependency
  pair. `--deps` additionally reclaims the global store's `archives/`,
  `trees/`, `index/` and `points/` (never the store root); `--build-cache`
  additionally removes the shared native Cargo cache. Each target is
  reported with its ownership scope. `vendor/`, manifests, lockfiles,
  sources and `.noct/` itself are preserved. No reference counting or
  auto-GC yet, as ADR-026 defers.

## 4. Formatter

`noct fmt` is normative for canonical style: it **MUST** be able to
losslessly transform between the density levels and block forms defined
in SYNTAX.md §§3, 6–7. Formatter behavior around optional semicolons is
specified in DECISIONS.md Issue 5 (formatter owns semicolon placement).

## 5. Linter

Default-on rules enforce things the grammar can't (unused imports,
unreachable match arms beyond exhaustiveness, etc.). Style-preference
rules — e.g., "prefer concise over explicit declaration style" — ship
**default-off**, per DECISIONS.md Issue 7 and STYLE_GUIDE.md §2, so
teams can opt in without the core language or default tooling mandating
a house style.

## 6. LSP

One official Language Server Protocol implementation backing editor
integrations (see STYLE_GUIDE.md §6 for the file-identity/branding
requirements editors should also honor: icon, syntax highlighting,
language mode, etc.).

Engine name: **noctivue-analyzer** (the rust-analyzer / tsserver
equivalent: hover, go-to-definition/type/implementation, completions,
references). The crate and binary stay `noctivue-lsp` for extension and
script compatibility; `InitializeResult.serverInfo.name` and the
`window/logMessage` beacon report `noctivue-analyzer`.

### 6.1 Hover standard

Hover (`textDocument/hover`) **MUST** resolve the specific identifier
under the cursor — not merely report the enclosing top-level item — and
render a card in this fixed section order:

```text
```noctivue
<signature>
```

Type: <type>

Declared in <location>.

<documentation>
```

- **Signature** (fenced `noctivue` block): the item's declaration shape
  (`fn greet(name: String) -> String`, `struct User { ... }`,
  `const MAX: Int`, `let user: String` for locals).
- **Type** (functions and locals only): the HIR-resolved type
  (`Type: (String) -> String`). Struct/enum/trait/const cards omit this
  line — their signature already carries the type information.
- **Declared in**: the file basename for user items and locals
  (`Declared in demo.nv.`; locals add `(local binding)`), or
  `Declared in std (builtin).` for built-ins.
- **Documentation**: the consecutive `///` doc-comment lines immediately
  above the item (STYLE_GUIDE.md §5), verbatim. Built-ins carry
  hand-written behavioral notes **verified against the interpreter**
  (`interp::eval_builtin`) — e.g. `print` writes *without* a trailing
  newline while `println` adds one; `to_int` returns `None` on parse
  failure; `assert` panics on `false`.
- Lookup order is scope-aware: qualified member uses (`user.name`)
  and struct-literal labels (`User { name: … }`) first, then the
  innermost local/param/pattern binding (shadowing-correct), then bare
  enum variants (`North`), then field/variant/method definitions at the
  cursor, then top-level items, then import aliases, then built-ins,
  then keywords, then reserved words, then prelude items. A local always
  shadows a top-level item of the same name, and a user-defined item
  always shadows a builtin. Keywords cannot be shadowed, so their table
  position is load-independence, not precedence.
- **Members.** `user.name` jumps to (and hovers) the struct's
  `FieldDecl`, typed via the HIR object type; the cursor must sit on the
  field part after the dot. Struct-literal labels resolve the same way;
  values after the colon resolve as ordinary expressions. Bare enum
  variants resolve to their `EnumVariant` (variants are in scope without
  a prefix). Field/variant/trait-method/impl-method definitions show
  `field Parent.name: Type` / `variant Parent::Variant` / `method`
  cards with name-only ranges.
- **Cross-file.** `textDocument/definition` resolves through the module
  graph (`vendor/` + manifest `path:` roots + stdlib): import aliases
  jump to the exporting file, and flat uses (`helper()` from a `path:`
  dep) jump to the provider's item with its name-only range. Bare module
  imports (`import pkg`) jump to the target file start. Open documents
  shadow disk reads. A name the graph cannot serve stays same-file (or
  null) rather than a wrong guess.
- **Type & implementation.** `textDocument/typeDefinition` maps the
  deepest HIR expression type at the cursor to its nominal declaration
  (`Option<User>` → `User`; primitives/`Unknown` return null), same-file
  first then cross-file. `textDocument/implementation` maps a trait
  member/trait/impl-method cursor to every `impl Trait` method site,
  same-file plus graph closure (empty list when no trait owns the name).
- **Keywords (present and future).** Every keyword the language defines
  MUST have a hover entry consisting of a usage template as the
  signature plus a one-to-two-line role summary (`Declared in keyword.`).
  Adding a new keyword to the lexer without its hover entry is an
  **incomplete change** — the entry lives in `keyword_hover` in
  `compiler/src/analysis.rs`, next to the grammar's keyword lists in
  `gen_syntax_highlighting.rs`, so the two stay in sync by proximity.
  Reserved words share one explicit note (`Declared in keyword
  (reserved).`: recognized by the lexer, not part of the language, do
  not use as identifiers). Prelude literals and constructors
  (`true`/`false`/`None`/`Some`/`Ok`/`Err`) carry signatures plus a
  `Type:` line under `Declared in prelude.`
- If no identifier is under the cursor, or the identifier is unknown,
  the server returns **nothing**. There is deliberately no "enclosing
  item" fallback — hovering whitespace inside `main` showing
  `fn main()` is a bug, not a feature. The server **MUST NOT** echo raw
  source text as "documentation" either.
- Covered by unit tests in `compiler/src/analysis.rs` (`analysis::tests`):
  call-site hover, builtin card, definition hover, local hover, `Type:`
  / `Declared in` lines, doc comments at definition and call sites,
  keyword templates, reserved-word notes, prelude literals,
  whitespace/unknown-shows-nothing, usage→definition (call sites,
  locals, params, shadowing, imports), name-only spans, scope-aware
  param cards, member-field and struct-label goto/hover, bare-variant
  cards, cross-file `path:`-dep targets, HIR type-at-cursor, and
  trait-context/impl-span collection; plus stdio protocol tests in
  `noctivue-lsp/tests/lsp_protocol.rs` (hover card, cross-file
  definition incl. capability advertisement, nestpkg hover/completion).

### 6.2 TextMate grammar source of truth

The VS Code TextMate grammar (`editors/vscode/syntaxes/
noctivue.tmLanguage.json`) is **generated**, not hand-maintained, from
the compiler's token definitions:

```text
cargo run -p compiler --bin gen_syntax_highlighting
```

The generator writes keys in **camelCase** (`scopeName`, `fileTypes`),
which is what `vscode-textmate` reads — snake_case keys (`scope_name`,
`file_types`) fail grammar registration **silently**, with VS Code
reporting "No TM Grammar registered for this language" and only
bracket-pair colorization working. Operator patterns use
`regex::escape` output verbatim (no extra backslash prefix): a doubled
escape (`\\(`) is a hard Oniguruma compile error that likewise kills the
whole grammar load. Multi-character operators are emitted before their
single-character prefixes (`->` before `-`), and the function-call
pattern before the generic variable pattern, because TextMate applies
the first match in order.

### 6.3 Theme compatibility (scope-naming convention)

The extension must color correctly under **whatever theme the user runs**,
not just the bundled Noctivue Dark theme. The mechanism is scope naming,
not per-theme rules:

- Every emitted scope uses a **standard TextMate prefix** plus a
  `.noctivue` suffix (`keyword.control.noctivue`, `string.quoted.double.
  noctivue`, `entity.name.type.noctivue`, ...). Stock themes match on the
  prefix, so 21 of 23 scopes resolve to colors in Dark+, Light+, Dark
  Modern, and High Contrast Black with zero Noctivue-specific rules.
- The 2 remaining scopes are both `punctuation.*`, which stock themes
  deliberately leave at the default foreground **for every language**
  (same as Rust/Python/Go) — this is conventional, not a gap.
- The bundled Noctivue Dark theme (`editors/vscode/themes/`) covers all
  23 scopes exactly, including interpolation punctuation and escapes.
- `editors/vscode/audit-theme.js` re-verifies this: it loads the grammar,
  enumerates every emitted scope, and reports the best-matching rule in
  any theme JSON (`node audit-theme.js <theme.json>...`), following
  `"include"` chains. Re-run it after any grammar change.

## 7. Security Posture

Sophisticated capability-oriented sandboxing is explicitly **Deferred**
past MVP (design brief §28) — language, compiler, runtime, package
system, and FFI are established first; capability security matures once
the ecosystem exists to secure.
