<#
.SYNOPSIS
  Assemble the Noctivue SDK tree and archive it.

.DESCRIPTION
  Release tooling for the Noctivue SDK (see the SDK 1.0.0 plan). The layout
  matches the stdlib resolver: <exe_dir>/../lib/noctivue/stdlib.

  Windows x64 is the supported SDK host for 1.0.0, so this script targets
  Windows PowerShell 5.1+ and produces a zip.
#>
[CmdletBinding()]
param(
    [string] $Version = '0.0.1',
    [string] $Target = 'x86_64-pc-windows-msvc',
    [string] $BinDir = 'target\debug',
    [string] $OutDir = 'target\sdk',
    [string] $StdlibDir = 'stdlib',
    [string] $DocsBuild = 'website\build',
    [string] $TemplatesDir = '',
    [string] $SourceDateEpoch = '',
    [switch] $SkipArchive
)

$ErrorActionPreference = 'Stop'

function New-DeterministicZip([string] $sourceDir, [string] $destination, [DateTime] $stamp) {
    Add-Type -AssemblyName System.IO.Compression | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem | Out-Null
    if ($stamp.Year -lt 1980) { $stamp = [DateTime]::new(1980, 1, 1, 0, 0, 0, [DateTimeKind]::Utc) }
    if (Test-Path $destination) { Remove-Item -Force $destination }

    # Sorted entries, fixed timestamps and a fixed compression level: the
    # archive bytes depend only on the staged content.
    $files = Get-ChildItem $sourceDir -Recurse -File |
        Sort-Object { $_.FullName.Substring($sourceDir.Length + 1) }

    $stream = [IO.File]::Open($destination, [IO.FileMode]::CreateNew)
    try {
        $zip = [System.IO.Compression.ZipArchive]::new(
            $stream, [System.IO.Compression.ZipArchiveMode]::Create, $true)
        try {
            foreach ($file in $files) {
                $relative = $file.FullName.Substring($sourceDir.Length + 1).Replace('\', '/')
                $entry = $zip.CreateEntry($relative, [System.IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime = [DateTimeOffset]::new($stamp)
                $entryStream = $entry.Open()
                try {
                    $input = [IO.File]::OpenRead($file.FullName)
                    try { $input.CopyTo($entryStream) } finally { $input.Dispose() }
                } finally { $entryStream.Dispose() }
            }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
}

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
function Resolve-UnderRoot([string] $path) {
    if ([IO.Path]::IsPathRooted($path)) { return $path }
    return (Join-Path $root $path)
}

$binPath = Resolve-UnderRoot $BinDir
$outPath = Resolve-UnderRoot $OutDir
$stdlibPath = Resolve-UnderRoot $StdlibDir
$docsPath = Resolve-UnderRoot $DocsBuild
$templatesPath = if ($TemplatesDir) { Resolve-UnderRoot $TemplatesDir } else { '' }

$exeSuffix = if ($Target -match 'windows') { '.exe' } else { '' }
$noct = Join-Path $binPath "noct$exeSuffix"
$lsp = Join-Path $binPath "noctivue-lsp$exeSuffix"

foreach ($required in @($noct, $lsp)) {
    if (-not (Test-Path $required -PathType Leaf)) {
        throw "missing binary: $required (build it first, or pass -BinDir)"
    }
}
if (-not (Test-Path $stdlibPath -PathType Container)) {
    throw "missing stdlib directory: $stdlibPath"
}

$stageName = "noctivue-$Version-$Target"
$stage = Join-Path $outPath $stageName
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
foreach ($dir in @('bin', 'lib\noctivue\stdlib', 'lib\noctivue\runtime-native', 'lib\noctivue\runtime-native-nv', 'share\noctivue\docs', 'share\noctivue\templates')) {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage $dir) | Out-Null
}

Write-Host "staging $stageName"
Copy-Item $noct (Join-Path $stage 'bin')
Copy-Item $lsp (Join-Path $stage 'bin')
Copy-Item (Join-Path $stdlibPath '*') (Join-Path $stage 'lib\noctivue\stdlib') -Recurse -Force
# `noct build` compiles the runtime as a path dependency; the SDK ships its
# source so native builds work outside a development checkout.
Copy-Item (Join-Path $root 'runtime-native') (Join-Path $stage 'lib\noctivue\runtime-native') -Recurse -Force
$nativeNvBuild = Join-Path $stage 'lib\noctivue\runtime-native-nv'
python (Join-Path $root 'runtime-native-nv\build.py') --noct $noct --output-dir $nativeNvBuild
if ($LASTEXITCODE -ne 0) {
    throw "failed to build Noctivue native runtime objects"
}
foreach ($runtimeObject in @('runtime.obj', 'glue.obj', 'kernel32.lib')) {
    if (-not (Test-Path (Join-Path $stage "lib\noctivue\runtime-native-nv\$runtimeObject") -PathType Leaf)) {
        throw "missing staged Noctivue runtime object: $runtimeObject"
    }
}
$lldLink = Get-Command lld-link -ErrorAction SilentlyContinue
if ($lldLink) {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage 'tools') | Out-Null
    Copy-Item $lldLink.Source (Join-Path $stage 'tools\lld-link.exe') -Force
} else {
    throw "lld-link not found; install LLVM and add it to PATH"
}
Copy-Item (Join-Path $root 'LICENSE') $stage
Copy-Item (Join-Path $root 'README.md') $stage

if (Test-Path $docsPath -PathType Container) {
    Copy-Item (Join-Path $docsPath '*') (Join-Path $stage 'share\noctivue\docs') -Recurse -Force
} else {
    Write-Warning "docs build not found at $docsPath; SDK ships without offline docs"
    Remove-Item (Join-Path $stage 'share\noctivue\docs') -Recurse -Force
}

if ($templatesPath -and (Test-Path $templatesPath -PathType Container)) {
    Copy-Item (Join-Path $templatesPath '*') (Join-Path $stage 'share\noctivue\templates') -Recurse -Force
} else {
    Remove-Item (Join-Path $stage 'share\noctivue\templates') -Recurse -Force
}

$manifest = [ordered]@{
    schema     = 'noctivue-sdk/v1'
    version    = $Version
    target     = $Target
    layout     = [ordered]@{
        bin       = 'bin'
        stdlib    = 'lib/noctivue/stdlib'
        runtime   = 'lib/noctivue/runtime-native'
        runtimeNv = 'lib/noctivue/runtime-native-nv'
        templates = 'share/noctivue/templates'
        docs      = 'share/noctivue/docs'
    }
    components = [ordered]@{
        noct         = $Version
        noctivueLsp  = $Version
        stdlib       = $Version
        runtimeNv    = $Version
        lldLink      = $Version
    }
    libraries  = 'registry'
}
$manifestJson = $manifest | ConvertTo-Json -Depth 6
[IO.File]::WriteAllText((Join-Path $stage 'sdk.json'), $manifestJson + "`n", (New-Object System.Text.UTF8Encoding($false)))

$epoch = if ($SourceDateEpoch) { [int64] $SourceDateEpoch } elseif ($env:SOURCE_DATE_EPOCH) { [int64] $env:SOURCE_DATE_EPOCH } else { 0 }
$stamp = [DateTimeOffset]::FromUnixTimeSeconds($epoch).UtcDateTime
Get-ChildItem $stage -Recurse -File | ForEach-Object {
    $_.LastWriteTimeUtc = $stamp
    $_.CreationTimeUtc = $stamp
}

$files = Get-ChildItem $stage -Recurse -File | Where-Object { $_.Name -ne 'SHA256SUMS' } | Sort-Object FullName
$lines = foreach ($file in $files) {
    $relative = $file.FullName.Substring($stage.Length + 1).Replace('\', '/')
    $hash = (Get-FileHash -Algorithm SHA256 -Path $file.FullName).Hash.ToLowerInvariant()
    "$hash  $relative"
}
[IO.File]::WriteAllText((Join-Path $stage 'SHA256SUMS'), (($lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))

$sizeMb = [math]::Round(((Get-ChildItem $stage -Recurse -File | Measure-Object Length -Sum).Sum / 1MB), 1)
Write-Host ("staged {0} files, {1} MB" -f (($files | Measure-Object).Count + 1), $sizeMb)

if (-not $SkipArchive) {
    $extension = if ($Target -match 'windows') { '.zip' } else { '.tar.gz' }
    $archive = Join-Path $outPath "$stageName$extension"
    if (Test-Path $archive) { Remove-Item -Force $archive }
    if ($extension -eq '.zip') {
        New-DeterministicZip -sourceDir $stage -destination $archive -stamp $stamp
    } else {
        tar -czf $archive -C $stage .
    }
    $archiveHash = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
    Write-Host "archive $archive"
    Write-Host "sha256  $archiveHash"
}
