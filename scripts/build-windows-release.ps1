# Stage a release, verify a real per-user installation, then publish only verified files.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$Target = 'x86_64-pc-windows-msvc'
)
$ErrorActionPreference = 'Stop'
if (Test-Path Env:OPCLOOK_CHECK_ONLY_SKIP_RESOURCES) { throw 'Windows resources are required' }

function Invoke-SetupCheck([string]$Exe, [string[]]$Options) {
    $process = Start-Process -FilePath $Exe -ArgumentList $Options -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "$Exe failed with code $($process.ExitCode)" }
}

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

    & "$PSScriptRoot/package-release.ps1" -Configuration release -Target $Target
    $package = Join-Path $metadata.target_directory "$Target/release/package"
    $out = (New-Item -ItemType Directory -Force -Path $Destination).FullName
    $setupName = "$name-Setup-x64"
    $installer = Join-Path $out "$setupName.exe"
    & $iscc "/DPackageDir=$package" "/DOutputDirPath=$out" "/DOutputName=$setupName" "/DAppVersion=$version" "$PSScriptRoot/opclook.iss"
    if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed' }

    $work = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
    $app = Join-Path $work 'OPCLook test'
    $silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    Invoke-SetupCheck $installer ($silent + @('/TASKS=""', "/DIR=`"$app`""))
    $exe = Join-Path $app 'opclook.exe'
    try {
        foreach ($file in Get-ChildItem -LiteralPath $package -File -Recurse) {
            $copy = Join-Path $app ([IO.Path]::GetRelativePath($package, $file.FullName))
            if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
                throw "Installed file does not match the release payload: $copy"
            }
        }
        & (Join-Path $app 'opclook-cli.exe') --help
        if ($LASTEXITCODE -ne 0) { throw 'Installed CLI did not start' }
    } finally {
        Invoke-SetupCheck (Join-Path $app 'unins000.exe') $silent
    }
    if (Test-Path -LiteralPath $exe) { throw 'The installed client was not removed' }
    Write-Host 'Installer verification passed: installed files, CLI launch, uninstall.'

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
