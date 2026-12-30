# Noctivue for VS Code

Language support for [Noctivue](https://github.com/noctivue/noctivue) (`.nv`
source, `.nvir` interface/IR, `.nvc` build artifacts) and for `nestpkg`
manifests, lockfiles and workspace files (`nestpkg.nvpm`, `*.nvpm`,
`nestpkg.lock`, `nestpkg.workspace`).

## Features

- **Syntax highlighting** for Noctivue, generated from the compiler's
  canonical token table (never hand-edited), plus a grammar for the nestpkg
  manifest/lock/workspace format.
- **Noctivue Dark theme** - a dark theme with a vivid multi-hue palette
  covering every scope both grammars emit, plus semantic colors for the
  language server's token legend (including method calls, field properties,
  package namespaces and documentation comments). Also works under any other
  theme: every scope uses a standard TextMate prefix.
- **Language configuration** - comments, brackets, smart indentation for
  colon blocks, and a word pattern that keeps `@package-names` whole.
- **Snippets** - `derive`, `shift`, `async shift`, `task_group`, `archetype`,
  `state`, `contract`, `extend`, `alias`, `const`, `private derive`, `route`,
  and `import`.
- **Language server integration** (when the server is available):
  diagnostics, hover, go-to-definition/type/implementation, completion,
  signature help, references, rename, document/workspace symbols, formatting,
  semantic tokens, folding and code actions.

## Language style

Noctivue uses role-specific declarations and colon-led blocks. `derive` is for
pure functions; `shift` is for effect-capable functions. `archetype` and
`state` declare data, `<-` separates typed initializers, and declarations are
public to importing modules unless marked `private`.

```nv
archetype Point:
    x: Int
    y: Int

derive squared_length(point: Point) -> Int:
    point.x * point.x + point.y * point.y

shift main():
    let point: Point <- Point { x: 3, y: 4 }
    println("{squared_length(point)}")
```

## Install

Install the platform VSIX with the `code` CLI:

```bash
code --install-extension noctivue-<version>-<platform>.vsix
```

or open the Extensions view, `...` menu, **Install from VSIX...**, and pick the
file. Use the VSIX matching your platform when it bundles the language server
and pick **Noctivue Dark** from the color theme picker if you want the bundled
theme.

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

From `editors/vscode`:

```bash
npm install
npm run check        # tsc --noEmit
npm run lint         # eslint src
npm run bundle       # node esbuild.js -> out/extension.js
npm run compile      # check + bundle
npm run audit-theme  # every grammar scope has a theme color
```

The Noctivue grammar is generated from the repository root:

```bash
cargo run -p compiler --bin gen_syntax_highlighting
```

Re-run `npm run audit-theme` after any grammar change: `tools/audit-theme.js`
enumerates every scope in `syntaxes/*.tmLanguage.json` and fails with the list
of scopes the theme does not cover.

### Tests

The smoke tests run inside a real VS Code instance downloaded by
`@vscode/test-electron` (first run downloads VS Code, later runs reuse it):

```bash
npm test
```

The runner launches VS Code 1.91.0 by default - the engine floor declared in
`package.json` - for deterministic results; set `VSCODE_TEST_VERSION` to
smoke-test another build (for example `stable`). A trace flag (`--verbose`) is
passed on purpose: without it VS Code's main process can exit before the
extension host connects on slower machines, which silently runs zero tests.

They open `tests/fixtures/ws` (a `nestpkg.nvpm` plus a `.nv` file), activate
the extension, and check that it activates, registers both commands,
contributes the theme, and - when `noctivue.lsp.serverPath` points at an
existing server binary - that the language client reaches the running state.
The fixture's `.vscode/settings.json` is generated by
`src/test/runTest.ts`: it points at `target/debug/noctivue-lsp[.exe]` (or the
release build) of this checkout when one exists. Without a binary the client
test is skipped with a message; build one with `cargo build -p noctivue-lsp`.

## Packaging

Per-platform VSIX with the bundled server:

```bash
cargo build --release -p noctivue-lsp
npm run package:platform        # compile + bundle:server + package.js
```

`bundle-server.js` copies `target/release/noctivue-lsp[.exe]` into
`bin/<platform>-<arch>/` (falling back to `target/debug`, documented on the
console). `package.js` runs `vsce package --no-dependencies --target
<platform>`; pass a target explicitly with `node package.js win32-x64`.
`bin/` is only shipped when bundling ran - `package.js` refuses to package
without the server for the target.

## License

MIT
