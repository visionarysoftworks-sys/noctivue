# noctivue-analyzer — Noctivue Language Server

`noctivue-analyzer` is the editor-facing intelligence engine for Noctivue
(the rust-analyzer / tsserver equivalent: hover, go-to-definition,
completions, references). It uses the compiler frontend and communicates
over standard input/output using JSON-RPC and the Language Server
Protocol.

Binary compatibility note: the crate and binary are still named
`noctivue-lsp` (`target/release/noctivue-lsp.exe`) so the VS Code
extension and scripts keep working. `InitializeResult.serverInfo.name`
and the `window/logMessage` beacon already report `noctivue-analyzer`.

## Build and run

From the repository root:

```text
cargo build --release -p noctivue-lsp
```

The binary is written to:

```text
target/release/noctivue-lsp.exe
```

The server is normally started by the VS Code extension. For protocol
debugging, it can also be launched directly over stdio by an LSP client.

## Supported editor features

The current server advertises and handles (`.nv` unless noted):

- Full-document synchronization
- Diagnostics on open and change (`.nv` via the compiler; `*.nvpm` /
  `nestpkg.lock` / `nestpkg.workspace` via the shared `nestpkg` parser)
- Hover information (`.nv` §6.1 cards; nestpkg package, workspace,
  key/tier/version cards)
- Go to definition (`.nv` only — nestpkg returns null)
- Completion (`.nv` compiler definitions and lexer keywords; nestpkg
  sections/keys/tiers/workspace entries)
- References and rename (same document only)
- AST-based `.nv` document symbols; nestpkg document/workspace symbols
- Document formatting (`.nv` whitespace normalization; nestpkg
  canonical `serialize_*` for package and lock files; safe normalization
  for workspace manifests and invalid files)
- Semantic tokens (`.nv` only — nestpkg coloring comes from its
  TextMate grammar)
- Signature help
- Code-action requests

One binary serves both languages: URIs ending in `.nvpm` route to the
package manifest schema, `nestpkg.lock` to the lockfile schema, and
`nestpkg.workspace` to the workspace schema; source files use the `.nv`
pipeline. The VS Code extension ships both language IDs in the same VSIX
(no second extension, no second server).

The server version beacon is emitted through `window/logMessage` when
the client finishes initialization. This makes it possible to confirm
which binary VS Code is actually running.

## Compiler integration

Analysis currently reuses the public compiler analysis API for `.nv`:

```text
source -> lexer -> parser -> resolver -> type checker -> analysis queries
```

The LSP should not maintain a second parser or type system. New language
features should first be represented in the compiler AST/HIR and then
exposed through `compiler::analysis`.

Package, lock, and workspace manifests use the shared `nestpkg` crate
(the same parser `noct` uses — ADR-017 deliberately bypasses the full
compiler frontend here), so CLI and LSP validation cannot drift.

## M1–M6 editor scope

The server exposes compiler-backed language behavior and package tooling
available through M1–M6:

- M1–M3: compiler diagnostics, hover, completion, navigation, and
  source-level symbols.
- M4–M5: tasks, structs/enums/traits/impls, workspace manifest routing,
  package-aware analysis, and workspace symbol search over open files.
- M6: current compiler keyword completion and AST-based outline support,
  including concise declarations and task/type members.

This is editor integration, not a claim that every backend implements
every language feature. In particular, M7/WIT component integration,
managed-WASM UI rendering, and runtime/debugger parity are not provided
by the LSP.

## VS Code client

The matching client lives in `editors/vscode`. Build and install the
developer extension with:

```text
cd editors/vscode
npm install
npm run compile
npx vsce package --no-dependencies --out noctivue-0.0.14.vsix
code --install-extension noctivue-0.0.14.vsix --force
```

Set `noctivue.lsp.serverPath` when the server is not in the extension's
expected repository-relative `target/release` location.

## Current limitations

- Workspace analysis currently uses open-document state; unopened
  project files are not indexed by the server yet.
- `.nv` references and rename remain lexical and same-document only.
- Signature help covers the built-in signatures currently encoded by
  the server rather than all user-defined callables.
- Formatting is intentionally conservative and currently normalizes
  trailing whitespace and the final newline.
- Code-action requests are supported at the protocol boundary but do
  not yet provide automatic fixes.
- Full module-graph analysis depends on the compiler's module resolver;
  the LSP must not infer imports by text concatenation.
