# Changelog

## 0.1.2-phoenix

- Added redesigned declaration, visibility, route, and type syntax support.
- Updated snippets and contextual syntax highlighting.
- Added parser, LSP, and formatter integration for redesigned language forms.

## 0.1.1

Complete rebuild of the extension against the current language server:

- New TypeScript shell: `client.ts` (LSP client lifecycle), `server.ts`
  (server discovery and download), `config.ts` (typed settings), `status.ts`
  (status bar), `commands.ts`, and an `extension.ts` limited to wiring. The
  extension exports a narrow `NoctivueApi` (`clientState()`) for tests.
- Settings forwarded to the server use exactly the keys it parses
  (`workspaceFeatures`, `workspaceDiagnostics`, `workspaceMaxFiles`,
  `workspaceExclude`); no phantom settings.
- Server discovery: configured path, bundled platform binary, development
  checkout (`target/release` then `target/debug`), downloaded copy in global
  storage, then a Download / Set Path prompt.
- Restart on changes to `noctivue.lsp.enabled` and `noctivue.lsp.serverPath`;
  live trace-level updates.
- Regenerated Noctivue TextMate grammar from the compiler's canonical token
  table; new hand-maintained nestpkg grammar for manifests, lockfiles and
  workspace files.
- New **Noctivue Dark** theme covering every scope both grammars emit plus
  semantic token colors for the server's full legend (namespace, type,
  function, method, property, variable, keyword, modifier, string, number,
  comment and documentation comments). The palette uses distinct hues for
  package namespaces, methods, fields, types, declarations, literals and
  documentation, with bracket-pair accent colors, and the grammar now emits
  dedicated scopes for `@package` namespaces, method calls and field access.
  `tools/audit-theme.js` (`npm run audit-theme`) fails on any uncovered scope.
- `@vscode/test-electron` smoke tests in `src/test/` over a scratch workspace
  fixture (`tests/fixtures/ws`): activation, command registration, theme
  contribution and, when a server binary is discoverable, the language client
  reaching running state.
- ESLint flat config (`eslint.config.mjs`) and `npm run lint`.
- Packaging: `bundle-server.js` (server into `bin/<platform>-<arch>/`) and
  `package.js` (`vsce package --no-dependencies --target <platform>`), with
  `npm run package:platform`; `.vscodeignore` ships only runtime files.
- Rewritten language configurations (colon-block indentation, no backtick
  auto-close) and snippets (`fn`, `struct`, `enum`, `main`, `task`, `trait`,
  `impl`, `match`, `derive`, `import @std`).

The old M1 extension (`0.0.15`) is archived under `editors/archive/`; only
its icons were reused.

### Contrast

- Theme colors raised to WCAG levels after a full contrast audit: line
  numbers `#465366` -> `#5d6c82` (3.62:1), focus border `#2b3a4d` ->
  `#52627a` (3.12:1), widget/suggest/hover/panel borders `#1f2937` ->
  `#52627a` (3.12:1), comments and punctuation `#6b7f8a` -> `#7c8aa0`
  (5.52:1). Whitespace markers stay deliberately subtle (1.49:1).
- Every text/semantic token now clears 4.5:1 on the editor, widget and
  sidebar backgrounds; the white-looking tokens (editor text, active line
  number, terminal) range from 12.17:1 to 15.49:1.
# 0.1.2-phoenix

- Added redesigned declaration, visibility, route, and type syntax support.
- Updated snippets and contextual syntax highlighting.
- Added parser, LSP, and formatter integration for redesigned language forms.
