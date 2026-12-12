# M7 mixed-tier interop

This runnable example exercises Noctivue's native package baseline and
integration tiers 2–5 in one application:

| Tier | Package | Demonstration |
|---|---|---|
| Native | `base` | Import a package function and call it from Noctivue |
| C ABI | `cverify` | Link a host object and call its exported C symbol |
| C++ shim | `cppcheck` | Generate and compile the declared C++17 binding shim |
| WASM component | `math` | Call a scalar function from a WIT component |
| Foreign runtime | `jscheck` | Opt into a Node 24.23.0 worker and call its typed binding |

The packages are checked-in, deterministic path dependencies. `jscheck` is
explicitly opted in, and this example does not claim registry-signature or
independently published dependency evidence; those are covered by separate M7
acceptance gates.

## Requirements

- A Noctivue Rust host toolchain for the current machine
- A C++17 compiler (`CXX` may select it)
- `wasm-tools` 1.264.0
- Node.js 24.23.0

## Prepare and run

From this directory, generate the host C object and WASM component, then build
and run the application in frozen/offline mode:

**Linux**

```sh
./prepare.sh
export NOCT_NODE="$(command -v node)"
cargo run --manifest-path ../../Cargo.toml -p noct-cli -- \
  build main.nv --backend cranelift --frozen --offline -o .noct/m7-interop
./.noct/m7-interop
```

**Windows PowerShell**

```powershell
# For a MinGW setup, select the GNU Rust host and compiler.
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
$env:CXX = (Get-Command g++).Source
$env:PATH = (Split-Path $env:CXX) + ";" + $env:PATH
.\prepare.ps1
$env:NOCT_NODE = (Get-Command node).Source
cargo run --manifest-path ..\..\Cargo.toml -p noct-cli -- build main.nv --backend cranelift --frozen --offline -o .noct\m7-interop.exe
& .\.noct\m7-interop.exe
```

The expected output is `4242foreign-ok`. The build intentionally uses only
local path dependencies, so `--frozen --offline` needs no registry or network
access. The generated object, component, and executable are local build
artifacts and are not checked in.
