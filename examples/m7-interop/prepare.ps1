$ErrorActionPreference = "Stop"

$root = $PSScriptRoot
$hostInfo = & rustc -vV
if ($LASTEXITCODE -ne 0) {
    throw "rustc -vV failed"
}
$hostLine = $hostInfo | Where-Object { $_ -like "host: *" } | Select-Object -First 1
if (-not $hostLine) {
    throw "rustc did not report its host target"
}
$hostTarget = $hostLine.Substring(6)

switch ($hostTarget) {
    "x86_64-pc-windows-msvc" {
        $artifact = Join-Path $root "deps\cverify\lib\verify-msvc.obj"
    }
    "x86_64-pc-windows-gnu" {
        $artifact = Join-Path $root "deps\cverify\lib\verify-gnu.obj"
    }
    default {
        throw "unsupported rustc host for this example: $hostTarget"
    }
}

$artifactDirectory = Split-Path -Parent $artifact
New-Item -ItemType Directory -Force -Path $artifactDirectory | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $root ".noct") | Out-Null
& rustc --crate-type=lib --emit=obj --target $hostTarget `
    (Join-Path $root "deps\cverify\verify.rs") -o $artifact
if ($LASTEXITCODE -ne 0) {
    throw "could not compile the C ABI fixture for $hostTarget"
}

& wasm-tools parse (Join-Path $root "deps\math\component.wat") `
    -o (Join-Path $root "deps\math\component.wasm")
if ($LASTEXITCODE -ne 0) {
    throw "could not assemble the WIT component"
}
