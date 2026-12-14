# Noctivue

**Write it short. Write it all out. Same language.**

Noctivue is a general-purpose programming language built around colon-first
blocks and a simple idea: the same program should be expressible at different
densities. A one-line script and a fully expanded module are the same language,
the same syntax tree, and the same runtime.

```nv
main(): println("Hello, Noctivue!")
```

Noctivue is pre-1.0 (`noct 0.0.1`). The compiler, interpreter, runtime, standard
library, and package ecosystem are under active development.

## Documentation

The official documentation is at
**[noctivue-docs.netlify.app](https://noctivue-docs.netlify.app)**.

It teaches only behavior the current build actually runs, and keeps a
[language status](https://noctivue-docs.netlify.app/docs/reference/status)
ledger for features that are still landing. Internal design and planning
documents are not published.

## Build from source

Requirements: Rust stable with Cargo.

```bash
git clone https://github.com/visionarysoftworks-sys/noctivue.git
cd noctivue
cargo build --release
```

The toolchain binary is `target/release/noct` (`noct.exe` on Windows):

```bash
./target/release/noct --help
```

## Quick start

Create `hello.nv`:

```nv
main():
    println("Hello, Noctivue!")
```

Run it:

```bash
noct run hello.nv
```

Or scaffold a project:

```bash
noct create hello_app
cd hello_app
noct run
```

`main` is the entry point and runs automatically; do not call it yourself.
`print` writes without a newline, `println` adds one.

## Repository layout

| Path | Contents |
|---|---|
| `compiler/` | Lexer, parser, type checker, HIR/NIR, and native code generation |
| `interp/` | Phase 1 interpreter |
| `runtime-native/` | Native runtime |
| `noct-cli/` | The `noct` toolchain: run, test, build, fmt, lint, doc, and package commands |
| `noctivue-lsp/` | Language server |
| `noctivue-syntax/` | Syntax definitions and highlighting assets |
| `nestpkg/` | Package manager core |
| `stdlib/` | Standard library packages |
| `libs/` | In-tree library sources |
| `website/` | Documentation site (Docusaurus) |
| `editors/` | VS Code and Neovim support |
| `examples/` | Example programs |
| `tools/` | Developer tooling |
| `tests/` | Integration tests and fixtures |
| `assets/` | Icons and GUI assets |
| `deploy/` | Deployment configuration |
| `flagship/` | Core GUI libraries |
| `incubator/` | Experimental libraries |

## Contributing

Contributions are welcome. Read
[CONTRIBUTING.md](CONTRIBUTING.md) first, and note the
[Code of Conduct](CODE_OF_CONDUCT.md).

- Bugs and feature requests: [GitHub Issues](https://github.com/visionarysoftworks-sys/noctivue/issues)
- Questions and help: [SUPPORT.md](SUPPORT.md)
- Security reports: [SECURITY.md](SECURITY.md) - never a public issue

## Sponsors

There are no sponsors yet. See [SPONSORS.md](SPONSORS.md) for how sponsorship
will be handled.

## License

MIT - see [LICENSE](LICENSE).
