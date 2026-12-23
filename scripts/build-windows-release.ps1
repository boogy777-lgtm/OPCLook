# Compile and verify the same installer for PR builds and release packages.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$Target = 'x86_64-pc-windows-msvc',
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release',
    [switch]$TestAllUsers
)
$ErrorActionPreference = 'Stop'
if (Test-Path Env:OPCLOOK_CHECK_ONLY_SKIP_RESOURCES) { throw 'Windows resources are required' }

Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $json = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    $metadata = $json | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'opclook').version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable version in Cargo.toml' }
    $name = "OPCLook-$version"
    $iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
    if (!$iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
    if (!(Test-Path -LiteralPath $iscc)) { throw 'Install Inno Setup 6 before packaging' }

    & "$PSScriptRoot/package-release.ps1" -Configuration $Configuration -Target $Target
    $package = Join-Path $metadata.target_directory "$Target/$Configuration/package"
    $out = (New-Item -ItemType Directory -Force -Path $Destination).FullName
    $setupName = "$name-Setup-x64"
    if ($Configuration -eq 'debug') { $setupName += '-debug' }
    $installer = Join-Path $out "$setupName.exe"
    & $iscc "/DPackageDir=$package" "/DOutputDirPath=$out" "/DOutputName=$setupName" "/DAppVersion=$version" "$PSScriptRoot/opclook.iss"
    if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed' }

    & "$PSScriptRoot/test-windows-installer.ps1" -Installer $installer -Package $package -TestAllUsers:$TestAllUsers
    if ($Configuration -eq 'debug') { return }

    $standalone = Join-Path $out "$name-x64.exe"
    Copy-Item (Join-Path $package 'opclook.exe') -Destination $standalone
    $portable = Join-Path $out "$name-Portable-x64.zip"
    Compress-Archive -Path "$package/*" -DestinationPath $portable -Force
    $checksums = foreach ($path in @($standalone, $installer, $portable)) {
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $([IO.Path]::GetFileName($path))"
    }
    $checksums | Set-Content -Encoding ascii -Path (Join-Path $out 'SHA256SUMS.txt')
    $checksums | Write-Host
} finally {
    Pop-Location
}
