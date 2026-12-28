# Contributing to Noctivue

Thanks for helping. Noctivue is an early-stage language, so the most useful
contributions are focused, well-tested, and easy to review.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to contribute

- Language design and compiler implementation
- Standard library and runtime work
- CLI, package manager, formatter, and LSP tooling
- VS Code and Neovim support
- Examples, documentation, and tests

## Before you start

- Small fixes, tests, and documentation changes can go straight to a pull
  request.
- For a substantial change, open an issue first so the design can be agreed on
  before you invest in it.
- Check existing issues and pull requests to avoid duplicate work.
- For crate responsibilities, execution flow, extension points, and test
  guidance, see the internal [development architecture guide](DEVELOPMENT.md).

## Development setup

Requirements:

- Rust stable with Cargo
- Node.js 20+ and npm (only for the documentation site in `website/`)

Build and test the workspace:

```bash
cargo build --workspace
cargo test --workspace
```

Useful narrower suites:

```bash
cargo test -p compiler
cargo test -p interp
cargo test -p runtime-native
cargo test -p noct-cli
cargo test -p noct-cli --test differential
```

Try the language:

```bash
cargo run -p noct-cli -- run path/to/file.nv
```

## Style

- Match the style and structure of the surrounding code.
- Keep changes focused; separate unrelated refactors from behavior changes.
- Prefer explicit, readable code over density in the compiler and runtime.
- Document behavior that is experimental or not yet implemented.
- Run `cargo fmt` before submitting if your change touches Rust formatting.

## Tests

- Add or update tests for every behavior change.
- Run the smallest relevant test suite before opening a pull request, and
  `cargo test --workspace` when practical.
- Documentation examples in `website/docs/` must run on the current build;
  `website/README.md` explains how to check them.

## Pull requests

1. Fork the repository and create a branch.
2. Make the change, with tests.
3. Describe what changed, why, and how you tested it.
4. Link the issue it closes, if any.
5. Keep the pull request reviewable - one topic per pull request.

Maintainers may ask for changes, split a pull request, or close a change that
does not fit the current roadmap.

## Contributor license agreement

There is no separate CLA to sign. By submitting a contribution you agree that
it is your own work and that you license it to the project under the
repository's [MIT License](LICENSE) (inbound = outbound). You retain copyright
in your contribution.

## Reporting bugs and security issues

- Bugs and feature requests: [GitHub Issues](https://github.com/visionarysoftworks-sys/noctivue/issues)
- Security vulnerabilities: follow [SECURITY.md](SECURITY.md) - do not open a
  public issue.

## Maintainer

- `visionarysoftworks-sys` - language design, compiler, runtime, tooling,
  examples, and project direction

See [GOVERNANCE.md](GOVERNANCE.md) for how decisions are made.
