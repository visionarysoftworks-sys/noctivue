# package-sdk

Assembles the Noctivue SDK tree and archives it. This is release tooling, not a
Noctivue library.

For 1.0.0 the supported SDK host is Windows x64 (D1), so the script is written
for Windows PowerShell 5.1+ and produces a `.zip`. The layout follows the
resolver's `<exe_dir>/../lib/noctivue/stdlib` convention:

```
noctivue-<version>-<target>/
├── bin/noct.exe
├── bin/noctivue-lsp.exe
├── lib/noctivue/stdlib/
├── lib/noctivue/runtime-native/  # migration fallback Rust runtime source
├── lib/noctivue/runtime-native-nv/ # direct-link runtime objects
├── tools/lld-link.exe
├── share/noctivue/docs/          # when a docs build is supplied
├── share/noctivue/templates/     # when a templates directory is supplied
├── LICENSE
├── README.md
├── SHA256SUMS
└── sdk.json
```

## Usage

From the repository root:

```powershell
# Smoke test with debug binaries, writing under target\sdk (gitignored)
.\tools\package-sdk\package-sdk.ps1 -BinDir target\debug

# Release artifact
.\tools\package-sdk\package-sdk.ps1 `
    -Version 1.0.0 `
    -BinDir target\release `
    -SourceDateEpoch 1767225600
```

Parameters:

| Parameter | Default | Meaning |
|---|---|---|
| `-Version` | `0.0.1` | SDK version written to `sdk.json` |
| `-Target` | `x86_64-pc-windows-msvc` | Host triple in the artifact name |
| `-BinDir` | `target\debug` | Where `noct.exe` and `noctivue-lsp.exe` are |
| `-OutDir` | `target\sdk` | Staging and archive output |
| `-StdlibDir` | `stdlib` | Stdlib tree copied to `lib/noctivue/stdlib` |
| `-DocsBuild` | `website\build` | Docs build copied to `share/noctivue/docs` if present |
| `-TemplatesDir` | `share\noctivue\templates` source (optional) | Template data |
| `-SourceDateEpoch` | `$env:SOURCE_DATE_EPOCH` or `0` | Fixed mtime for reproducible archives |
| `-SkipArchive` | off | Stage only, do not create the zip |

## Notes

- All staged file timestamps are normalized so two runs over the same inputs
  produce the same archive bytes. Verify with `Get-FileHash` on two runs.
- Libraries are not bundled (D2); the SDK ships the stdlib and fetches
  first-party libraries from the signed registry.
- The SDK bundles prebuilt Noctivue runtime objects for direct Windows native
  builds. Rust `runtime-native` source remains bundled as a migration fallback.
- `sdk.json` is the machine-readable manifest; `noct sdk info` will read it
  once that command exists (S3).
