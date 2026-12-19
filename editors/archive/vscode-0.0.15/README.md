# Noctivue for VS Code

Language support for [Noctivue](https://github.com/noctivue/noctivue) (`.nv` source,
`.nvir` interface/IR, `.nvc` build artifacts) plus `nestpkg` manifests
(`nestpkg.nvpm`, `*.nvpm`, `nestpkg.lock`): syntax highlighting, a matching
dark theme, snippets, file icons, and a Language Server Protocol (LSP)
integration — all in this one extension.

## Features

- **Syntax highlighting** — TextMate grammar covering keywords, types,
  functions, variables, strings (with `{interpolation}`), numbers,
  comments, and operators. Scope names use standard TextMate prefixes,
  so the language colors correctly under any theme — not just the
  bundled one.
- **Noctivue Dark theme** — a dark color theme tuned for the grammar
  (`Ctrl+K Ctrl+T`, pick *Noctivue Dark*).
- **LSP-powered editing** (requires the server, see below):
  - Diagnostics (errors and warnings as you type, import-aware via
    the compiler module graph)
  - Hover cards — signature, inferred `Type:`, `Declared in`, and
    `///` documentation for definitions, locals, built-ins, keywords,
    and prelude items
  - Go to definition and workspace-aware completions
  - Semantic tokens, document/workspace symbols, references, rename,
    formatting, signature help, and code-action support
- **Snippets** — `fn`, `struct`, `enum`, `main` starters.
- **File icons** — `.nv` files get the Noctivue owl mark in the Explorer.
- **nestpkg manifests** — `nestpkg.nvpm` / `nestpkg.lock` get their own
  language ID in the same extension: grammar highlighting, LSP
  diagnostics (same parser as `noct`), hover cards for keys/tiers /
  version forms, completions, outline symbols, and canonical formatting.

## Requirements

The editing features (diagnostics, hover, completions, and the rest) are
provided by the `noctivue-lsp` server binary. The extension looks for it in
this order:

1. `noctivue.lsp.serverPath` (explicit override)
2. `bin/<platform>/noctivue-lsp[.exe]` inside the installed extension
   (platform-specific VSIX)
3. `target/release` then `target/debug` in a development checkout
4. A server previously downloaded into the extension's global storage
5. Otherwise, a prompt to download it or set the path

To build and bundle the server into a platform-specific VSIX:

```text
cargo build --release -p noctivue-lsp
cd editors/vscode
npm install
npm run package:platform
```

`noctivue.lsp.serverDownloadUrl` controls the first-run download
(placeholders `{version}`, `{platform}`, `{exe}`). Syntax highlighting, the
theme, snippets, and file icons work with no setup.

## Extension Settings

| Setting | Default | Description |
|---|---|---|
| `noctivue.lsp.enabled` | `true` | Enable the Noctivue language server |
| `noctivue.lsp.serverPath` | `""` (auto-detect) | Path to the `noctivue-lsp` binary |
| `noctivue.lsp.serverDownloadUrl` | GitHub releases template | URL used when no server is bundled or configured (`{version}`, `{platform}`, `{exe}`) |
| `noctivue.lsp.workspaceFeatures` | `true` | Enable workspace-aware semantic tokens, symbols, references, rename, formatting, and signature help |
| `noctivue.diagnostics.workspace.enabled` | `true` | Analyze every Noctivue file in the workspace at startup and keep diagnostics for closed files |
| `noctivue.diagnostics.workspace.maxFiles` | `500` | Maximum files analyzed by one workspace scan |
| `noctivue.diagnostics.workspace.exclude` | `[]` | Directory names or path fragments skipped by the scan |
| `noctivue.excludeFetchedDependencies` | `true` | Keep `.noct/` out of the Explorer, search, and file watching |
| `noctivue.trace.server` | `"off"` | Trace LSP communication (`off`, `messages`, `verbose`) |

## Commands

| Command | Description |
|---|---|
| `Noctivue: Restart Language Server` (`noctivue.restartServer`) | Restart the LSP server |
| `Noctivue: Show Output` (`noctivue.showOutput`) | Open the language-server output channel |
| `Noctivue: Recheck Workspace` (`noctivue.recheckWorkspace`) | Re-run the workspace analysis |

## Release Notes

The detailed extension changelog is in
[`CHANGELOG.md`](https://github.com/noctivue/noctivue/blob/HEAD/CHANGELOG.md).

### 0.0.9

- Import aliases (`v.foo()`, `m.foo()`) no longer show false
  `unknown identifier` errors — diagnostics follow the module
  graph, matching `noct run`. Requires a server binary built from
  this release or later.

### 0.0.8

- Diagnostics are now import-aware: the server reads the open file's
  module graph, so uses of linked modules no longer show false
  `unknown identifier` errors and real import problems arrive with
  their compiler codes. Requires a server binary built from this
  release or later.

### 0.0.7

- Semantic tokens now come from the compiler lexer (exact
  keyword/function/type/variable/string/number/comment spans) and the
  Noctivue Dark theme defines `semanticTokenColors` for them.

### 0.0.6

- Fixed the server's missing `textDocument/semanticTokens/range`
  handler (previously surfaced as `Method not found` in the LSP log)
  and added `shutdown`/`exit` lifecycle handling.

### 0.0.5

- Updated the LSP client/server contract for Phase 5/6 tooling:
  semantic tokens, symbols, references, rename, formatting, signature
  help, and code actions.

### 0.0.1

- Initial release: TextMate grammar (generated from the compiler's token
  definitions), Noctivue Dark theme, snippets, file icons, and LSP
  client (diagnostics, hover, go-to-definition, completions).
