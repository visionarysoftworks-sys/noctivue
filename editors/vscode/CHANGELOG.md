# Changelog

## 0.1.0 (unreleased)

Complete rebuild of the extension against the current language server:

- New TypeScript shell: `client.ts` (LSP client lifecycle), `server.ts`
  (server discovery and download), `config.ts` (typed settings), `status.ts`
  (status bar), `commands.ts`, and an `extension.ts` limited to wiring.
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
- Rewritten language configurations (colon-block indentation, no backtick
  auto-close) and snippets (`fn`, `struct`, `enum`, `main`, `task`, `trait`,
  `impl`, `match`, `derive`, `import @std`).

The old M1 extension (`0.0.15`) is archived under `editors/archive/`; only
its icons were reused.
