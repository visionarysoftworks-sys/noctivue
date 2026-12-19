# Noctivue for VS Code

Language support for [Noctivue](https://github.com/noctivue/noctivue) (`.nv`
source, `.nvir` interface/IR, `.nvc` build artifacts) and for `nestpkg`
manifests, lockfiles and workspace files (`nestpkg.nvpm`, `*.nvpm`,
`nestpkg.lock`, `nestpkg.workspace`).

## Features

- **Syntax highlighting** for Noctivue, generated from the compiler's
  canonical token table (never hand-edited), plus a grammar for the nestpkg
  manifest/lock/workspace format.
- **Language configuration** - comments, brackets, smart indentation for
  colon blocks, and a word pattern that keeps `@package-names` whole.
- **Snippets** - `fn`, `struct`, `enum`, `main`, `task`, `trait`, `impl`,
  `match`, `derive`, `import @std`.
- **Language server integration** (when the server is available):
  diagnostics, hover, go-to-definition/type/implementation, completion,
  signature help, references, rename, document/workspace symbols, formatting,
  semantic tokens, folding and code actions.

## Requirements

The editing features beyond highlighting are provided by the
`noctivue-lsp` server binary (`noctivue-analyzer`). The extension looks for it
in this order:

1. `noctivue.lsp.serverPath` (explicit override)
2. `bin/<platform>-<arch>/noctivue-lsp[.exe]` inside the installed extension
3. `target/release` then `target/debug` in a development checkout
4. A server previously downloaded into the extension's global storage
5. Otherwise a prompt to **Download** it or **Set Path**

## Settings

| Setting | Default | Description |
|---|---|---|
| `noctivue.lsp.enabled` | `true` | Enable the language server (starts/stops it immediately) |
| `noctivue.lsp.serverPath` | `""` | Explicit `noctivue-lsp` path; empty means auto-discovery |
| `noctivue.lsp.serverDownloadUrl` | GitHub releases template | URL used for the first-run download (`{version}`, `{platform}`, `{exe}`) |
| `noctivue.trace.server` | `"off"` | LSP trace: `off`, `messages`, `verbose` |
| `noctivue.diagnostics.workspace.enabled` | `true` | Workspace index and workspace diagnostics |
| `noctivue.diagnostics.workspace.maxFiles` | `500` | File cap for one workspace scan |
| `noctivue.diagnostics.workspace.exclude` | `[]` | Extra directories skipped by the workspace scan |

The workspace settings are forwarded to the server as `workspaceFeatures`,
`workspaceDiagnostics`, `workspaceMaxFiles` and `workspaceExclude` - exactly
the keys the server reads.

## Commands

| Command | Description |
|---|---|
| `Noctivue: Restart Language Server` | Stop the server, re-resolve the binary, start it again |
| `Noctivue: Show Output` | Open the language-server output channel |

## Development

```bash
cd editors/vscode
npm install
npm run check     # tsc --noEmit
npm run bundle    # node esbuild.js -> out/extension.js
```

The Noctivue grammar is generated from the repository root:

```bash
cargo run -p compiler --bin gen_syntax_highlighting
```

## License

MIT
