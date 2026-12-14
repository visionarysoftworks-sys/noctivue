# Changelog

All notable changes to Noctivue are recorded here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Before 1.0, minor versions may change or remove language features.

## [Unreleased]

## [0.0.1] - 2026-12-14

Initial public, pre-1.0 snapshot.

### Added

- The Noctivue language: colon-first blocks and minimal, compact, and expanded
  writing styles.
- Compiler front end (lexer, parser, type checker), HIR/NIR, and the Phase 1
  interpreter.
- Native code generation via the Cranelift backend.
- The `noct` CLI: `run`, `run-vm`, `test`, `build`, `fmt`, `lint`, `doc`,
  `create`, `ast`, `diagnostics`, and package commands.
- Language server and editor support for VS Code and Neovim.
- Standard library foundation and the in-tree library sources.
- The official documentation site at
  [noctivue-docs.netlify.app](https://noctivue-docs.netlify.app).
