# LSP + VS Code Extension Overhaul Plan

Status: active. Owner: language tooling. Last updated: 2026-12-14.

This plan brings the VS Code extension and `noctivue-lsp` in line with the
current language, and makes diagnostics workspace-wide and persistent. It
supersedes the M1–M6 editor scope recorded in `noctivue-lsp/README.md` and
`editors/vscode/CHANGELOG.md`.

## Baseline

| Component | At plan start | Target |
|---|---|---|
| VS Code extension | `0.0.14`, `vscode-languageclient ^8`, engine `^1.80` | client `^12`, engine `^1.91` |
| LSP server | `0.0.15-m1-m6`, 15 handlers, FULL sync | workspace-aware, indexed, pull + push diagnostics |
| Diagnostics | only after `didOpen`, cleared on `didClose` | workspace-wide on startup, retained on close, invalidated on change |
| Grammar | generated from `compiler/src/tools/gen_syntax_highlighting.rs` | regenerated in the build; `@`, `#`, `\|`, `...` covered |
| Editor scope | M1–M6 surface | post-M7 language: `@std` imports, workspace manifests, derives, generics, closures, `#[repr(C)]`, managed/ARC, tasks/async |

## Verified problems

Diagnostics:

1. `editors/vscode/package.json` activated only on `onLanguage:*`; the server
   never started in a workspace with no open Noctivue file.
2. `noctivue-lsp/src/main.rs` discarded `initialize` params: no workspace
   folders, no initialization options, no client capabilities.
3. `didClose` published an empty diagnostics array, so squiggles disappeared
   when a tab closed.
4. Diagnostics were push-only and memory-only; a server restart lost them.
5. `workspace/didChangeWatchedFiles`, `didSave`, and
   `workspace/didChangeConfiguration` were ignored, although the extension
   creates file watchers.
6. No dependency invalidation: changing an imported file left importers
   stale.
7. Every analysis reloaded `ModuleGraph`, so a workspace scan was
   O(files × package size).
8. Package roots omitted the content store and workspace-shared dependencies.

Extension/protocol:

9. `vscode-languageclient` v8 (current: v12).
10. `configurationDefaults` used `".noct/**"`, which is not a configuration
    ID; those defaults never applied.
11. `noctivue.lsp.workspaceFeatures` was declared but never read.
12. `noctivue.restartServer` / `noctivue.showOutput` were registered in code
    but not contributed in `package.json`.
13. No `capabilities.untrustedWorkspaces` / `virtualWorkspaces`, no
    `extensionKind`.
14. Server discovery only worked in a dev checkout.
15. Grammar missed `@`, `#`, `|`, `...`; the npm build never regenerated it.
16. Semantic tokens encoded byte lengths; several helpers were not UTF-16
    correct.
17. References and rename were lexical and same-document only.
18. Signature help was a hardcoded 3-entry table; code actions always
    returned `[]`; workspace symbols only searched open documents.
19. Formatting for `.nv` was trailing-whitespace normalization, not
    `noct fmt`.

## Workstreams

### A. Extension and client modernization

- Upgrade `vscode-languageclient` 8 → 12; bump `engines.vscode` and
  `@types/vscode`.
- Contribute commands, `noctivue.trace.server`, `semanticTokenScopes`.
- Fix `configurationDefaults` to real configuration IDs.
- Declare `capabilities` (untrusted/virtual workspaces) and
  `extensionKind: ["workspace"]`.
- Server discovery that works from a VSIX: bundled per-platform binary,
  `noct lsp`, or `noctivue-lsp` on `PATH`; `serverPath` stays the override.
- React to configuration changes (restart on `serverPath`/`lsp.enabled`,
  re-apply `.noct` excludes).
- Grammar generator: emit `@`, `#`, `|`, `...`; derive keyword/operator tables
  from `lexer/token.rs`; regenerate during the build; improve string escapes.
- Language configuration: indentation rules, `onEnterRules` for colon blocks,
  `wordPattern`; drop the backtick auto-close.
- Snippets for `task`, `trait`, `impl`, `import @std/...`, `derive`, `match`.
- Add an extension smoke test.

### B. Server protocol foundation

- Read initialization options, client capabilities, and workspace folders.
- Advertise `positionEncoding: utf-16`.
- Explicit `TextDocumentSyncOptions` (`openClose`, `change`, `save`);
  handle `didSave`.
- Handle `workspace/didChangeConfiguration` and pull settings with
  `workspace/configuration`.
- Handle `workspace/didChangeWatchedFiles` with dynamic registration.
- Add `$/cancelRequest`, `$/progress`, and move analysis off the message loop.
- Fix UTF-16 handling everywhere; add a capability ↔ handler parity test.

### C. Workspace diagnostics and persistence

- Keep diagnostics and cached analysis on `didClose`; clear only on delete.
- Scan workspace folders on `initialized` in the background, honoring
  excludes (`.noct`, `target`, `node_modules`, `.git`, `vendor`, user globs).
- Index `URI → { text if open, version, analysis, diagnostics, symbols }`.
- Invalidate on watched-file changes: changed file plus importers, debounced.
- Add pull diagnostics (`textDocument/diagnostic`, `workspace/diagnostic`).
- Add a workspace analysis API that loads `ModuleGraph` once per package.
- Fix resolution roots: content store and workspace-shared dependencies.
- Settings: `noctivue.diagnostics.workspace.enabled`, `.exclude`, `.maxFiles`,
  `.debounceMs`, `.onSave`.

### D. Editor intelligence

- Cross-file references and rename.
- Context-sensitive completion: members after `.`, import paths (`@std/...`),
  named arguments, enum variants; `@` and `/` triggers; resolve docs.
- Signature help from resolved callables with an active parameter.
- `documentHighlight`, `inlayHint`, `foldingRange`, `selectionRange`.
- Real code actions and code lens; document links; call hierarchy.
- Semantic tokens: expanded legend, modifiers, delta, nestpkg.
- Official formatter for `.nv`, range and on-type formatting.
- Symbols for `derive`, `export *`, `impl Trait for Type`, `mod` children,
  enum payload fields; workspace symbols over the index.

### E. Compiler and shared crates

- Shared formatter crate/module (done: `compiler::fmt_v2`).
- Shared workspace-aware manifest/root resolution for CLI and LSP.
- `AnalysisResult` API that accepts a preloaded graph (done:
  `analyze_file_with_graph`), plus member/signature query helpers.
- One keyword table feeding lexer, hover, completion, and grammar generation.
- Central UTF-16 position utilities.
- Optional `noct lsp` subcommand.

### Separate tracks

- DAP debug adapter for the native runtime/VM.
- Test explorer integration (`noct test`).
- Task provider for `noct build/run`.

## Phasing

### P0 — correctness and persistence groundwork

UTF-16 fixes, parity test, keep diagnostics on `didClose`, capture workspace
folders and initialization options, `workspaceContains` activation, extension
manifest fixes, grammar tokens, client upgrade.

### P1 — workspace diagnostics

Background scan, index, watched files, `didSave`, configuration, invalidation,
per-package graph cache, store roots, pull and workspace diagnostics,
incremental sync.

### P2 — editor intelligence parity

Symbol fidelity, workspace symbols over the index, folding, highlights,
`prepareRename`, official formatter, quick-fix code actions, selection ranges,
semantic-token delta, document links, AST-backed signature help.

### P3 — depth

Cross-file references/rename, context completion, inlay hints, code lens, call
hierarchy, semantic-token modifiers, DAP, test explorer, task provider.

## Progress

- 2026-12-14: P0 landed.
  - UTF-16 positions fixed in semantic tokens, `word_at`, `text_before`,
    `nestpkg::full_range`, and `range_for_error_line`, with unit tests.
  - `positionEncoding: utf-16` advertised; workspace folders captured and
    `workspace/didChangeWorkspaceFolders` handled.
  - `didClose` keeps the last analysis and diagnostics; closed entries no
    longer shadow disk reads.
  - VS Code extension: client 8 → 12, engine `^1.91`, Node16 module
    resolution, `workspaceContains` activation, contributed commands,
    corrected `configurationDefaults`, trust/virtual-workspace
    capabilities, `extensionKind`, trace setting, settings
    synchronization, and `workspaceFeatures` forwarded.
  - Grammar regenerated with `@`, `#`, `|`, and `...`.
  - Protocol tests: advertised-method parity and `didClose` retention.
- 2026-12-14: P1 landed.
  - Cooperative workspace scan on `initialized`, excludes, cap, progress
    logging, generation queue.
  - Diagnostics index for unopened files; retention on close; deletion
    clears.
  - `workspace/didChangeWatchedFiles`, `didSave`, `didChangeConfiguration`,
    and the `noctivue/recheckWorkspace` command.
  - Pull diagnostics and workspace diagnostic reports.
  - Per-package `ModuleGraph` cache, reverse-dependency invalidation,
    content-store roots via `nestpkg::store_root()`, workspace-shared path
    dependencies, incremental text synchronization.
- 2026-12-14: P2 landed (two slices).
  - Workspace symbols over the full index with container names; outline
    fidelity for derives, export-star, impl traits, `mod` children.
  - Folding ranges, document highlights, selection ranges, `prepareRename`.
  - The official v2 formatter moved to `compiler::fmt_v2` and wired into LSP
    formatting (`noct fmt` uses the same code).
  - Quick-fix code actions from compiler `suggested_fix` edits.
  - Semantic-token delta with result ids.
  - Document links for resolvable imports.
  - Signature help from the resolved AST with active-argument tracking.
- 2026-12-14: VS Code distribution.
  - Server resolution order: `noctivue.lsp.serverPath` → bundled
    `bin/<platform>/` binary → development `target/` → previously
    downloaded server → first-run prompt.
  - First-run download into global storage, controlled by
    `noctivue.lsp.serverDownloadUrl` (`{version}`, `{platform}`, `{exe}`).
  - `bundle-server.js` and `package.js` produce a platform-specific VSIX
    (`npm run package:platform`); `bin/` is gitignored.
  - The VSIX packages cleanly with the client v12 manifest and LICENSE.

## Known follow-ups

- The v2 formatter's AST round-trip gate refuses many current stdlib files
  (`fmt_v2_corpus_passes_all_gates` fails). This predates the move into the
  compiler and leaves LSP formatting as a no-op on those files rather than
  writing a wrong result.
- Cross-file references/rename, context completion, inlay hints, code lens,
  call hierarchy, and semantic-token modifiers are still open.

## Testing

- `noctivue-lsp/tests/lsp_protocol.rs`: advertised-method parity, `didClose`
  retention, unopened-workspace-file diagnostics with watched-file refresh.
- Unit tests for UTF-16 helpers, incremental edits, folding, selection
  ranges, semantic-token deltas, workspace symbol flattening, and signature
  help in `main.rs`; UTF-16 ranges in `nestpkg.rs`.
- `cargo test -p compiler fmt_v2` for the formatter after the move.
- `cargo test -p noct-cli fmt` for the CLI formatting gates.
- Extension smoke test with `@vscode/test-electron`.
- `cargo test --workspace` stays green.
