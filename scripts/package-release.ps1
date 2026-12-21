param(
    [ValidateSet("x86_64-pc-windows-msvc")]
    [string]$Target = "x86_64-pc-windows-msvc",
    [ValidateSet("release", "debug")]
    [string]$Configuration = "release"
)

$ErrorActionPreference = "Stop"

function Assert-Win64Binary([string]$Path) {
    $reader = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw "Missing DOS header in $Path" }
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Missing PE header in $Path" }
        $machine = $reader.ReadUInt16()
        if ($machine -ne 0x8664) {
            throw ("{0} is not x64 (PE machine 0x{1:X4})" -f $Path, $machine)
        }
    } finally {
        $reader.Dispose()
    }
}

# The net helper's test build deliberately omits its elevation manifest.
if (Test-Path Env:OPCLOOK_CHECK_ONLY_SKIP_RESOURCES) { throw "Windows resources are required" }
if (Test-Path Env:OPCLOOK_HELPER_TEST_NO_MANIFEST) {
    throw "Cannot package a test-only net helper"
}

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $metadata = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw "Cannot resolve Cargo target directory" }
    $targetDir = ($metadata | ConvertFrom-Json).target_directory
    $output = Join-Path $targetDir "$Target\$Configuration"
    $buildFlags = @("--locked", "--target", $Target)
    if ($Configuration -eq "release") { $buildFlags += "--release" }

    $artifacts = foreach ($binary in "opclook", "opclook-cli", "opclook-nethelper") {
        cargo build @buildFlags --package $binary --bin $binary | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "$binary build failed" }
        $path = Join-Path $output "$binary.exe"
        Assert-Win64Binary $path
        $path
    }

    $package = Join-Path $output "package"
    if (Test-Path -LiteralPath $package) { Remove-Item -LiteralPath $package -Recurse -Force }
    New-Item -ItemType Directory -Path $package | Out-Null
    Copy-Item -LiteralPath $artifacts -Destination $package
    Copy-Item -LiteralPath "nethelper\nethelper.manifest", "README.md", "LICENSE" -Destination $package
    $docs = Join-Path $package "docs"
    New-Item -ItemType Directory -Path $docs -Force | Out-Null
    Copy-Item -Path 'docs/*.md' -Destination $docs
    foreach ($section in 'screenshots', 'releases') {
        Copy-Item -LiteralPath "docs/$section" -Destination $docs -Recurse
    }
    Write-Host "Windows x64 package ready: $package"
} finally {
    Pop-Location
}
