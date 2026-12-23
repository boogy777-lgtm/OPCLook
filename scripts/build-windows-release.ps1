# Package one x64 build. CI passes its staged directory, local builds can produce it here.
#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [ValidateSet('x86_64-pc-windows-msvc')]
    [string]$Target = 'x86_64-pc-windows-msvc',
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release',
    [string]$PackageDir,
    [string]$PreviousInstaller,
    [ValidatePattern('^[0-9a-fA-F]{40}$')]
    [string]$SigningThumbprint,
    [switch]$TestAllUsers
)
$ErrorActionPreference = 'Stop'
if ((Test-Path Env:OPCLOOK_CHECK_ONLY_SKIP_RESOURCES) -or (Test-Path Env:OPCLOOK_HELPER_TEST_NO_MANIFEST)) {
    throw 'Windows resources and the elevated helper manifest are required'
}

function Find-ISCC {
    $paths = @(
        (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    foreach ($path in $paths) {
        if ($path -and (Test-Path -LiteralPath $path -PathType Leaf)) { return $path }
    }
    throw 'Install Inno Setup 6 with the Russian language file before packaging'
}

function Invoke-PackageSigning([string]$Package, [string]$Thumbprint) {
    $tool = (Get-Command signtool.exe -ErrorAction SilentlyContinue).Source
    if (!$tool) {
        $tool = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
            Sort-Object FullName -Descending | Select-Object -First 1).FullName
    }
    if (!$tool) { throw 'Windows SDK signtool.exe not found' }
    # Select a key from the certificate store. No password in process arguments or ISCC logs.
    $params = 'sign', '/sha1', $Thumbprint, '/fd', 'SHA256', '/tr', 'http://timestamp.digicert.com', '/td', 'SHA256'
    foreach ($program in 'opclook.exe', 'opclook-cli.exe', 'opclook-nethelper.exe') {
        & $tool @params (Join-Path $Package $program) | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Could not sign $program" }
    }
    '/DSignTool'
    '/Ssigntool=$q' + $tool + '$q ' + ($params -join ' ') + ' $f'
}

Push-Location (Split-Path -Parent $PSScriptRoot)
$work = $null
try {
    $json = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    $metadata = $json | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'opclook').version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable version in Cargo.toml' }
    $name = "OPCLook-$version"
    $iscc = Find-ISCC
    if (!$PackageDir) {
        & "$PSScriptRoot/package-release.ps1" -Configuration $Configuration -Target $Target
        $PackageDir = Join-Path $metadata.target_directory "$Target/$Configuration/package"
    }
    $package = (Resolve-Path -LiteralPath $PackageDir).Path
    $client = Get-Item -LiteralPath (Join-Path $package 'opclook.exe')
    if ($client.VersionInfo.FileVersion -notin @($version, "$version.0")) { throw "Expected OPCLook $version in $package" }
    $out = (New-Item -ItemType Directory -Force -Path $Destination).FullName
    $work = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))).FullName
    $sign = @()
    if ($SigningThumbprint) {
        Copy-Item -LiteralPath $package -Destination "$work/signed" -Recurse
        $package = Join-Path $work 'signed'
        $sign = @(Invoke-PackageSigning $package $SigningThumbprint)
    }

    # Embed the exact documentation list in Setup for component
    # changes. A user's own files in docs must survive deselection.
    $cleanup = Join-Path $work 'docs.iss'
    $docs = Join-Path $package 'docs'
    $paths = @(Get-ChildItem -LiteralPath $docs -Recurse) + @(Get-Item -LiteralPath $docs)
    $statements = foreach ($item in $paths | Sort-Object { $_.FullName.Length } -Descending) {
        $relative = [IO.Path]::GetRelativePath($package, $item.FullName).Replace("'", "''")
        if ($relative -match '[{}\r\n]') { throw "Unsupported documentation filename: $relative" }
        if ($item.PSIsContainer) { "    RemoveDir(Base + '$relative');" }
        else { "    RemoveOwnedFile(Base + '$relative');" }
    }
    $statements | Set-Content -LiteralPath $cleanup -Encoding utf8BOM

    $setupName = "$name-Setup-x64"
    if ($Configuration -eq 'debug') { $setupName += '-debug' }
    $installer = Join-Path $out "$setupName.exe"
    & $iscc "/DPackageDir=$package" "/DOutputDirPath=$out" "/DOutputName=$setupName" "/DAppVersion=$version" "/DDocCleanup=$cleanup" @sign "$PSScriptRoot/opclook.iss"
    if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed' }
    if ($SigningThumbprint) {
        foreach ($file in @($installer) + @(Get-ChildItem "$package/*.exe" -File).FullName) {
            $signature = Get-AuthenticodeSignature -LiteralPath $file
            if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $SigningThumbprint) {
                throw "Invalid Authenticode signature on $file"
            }
        }
    }

    & "$PSScriptRoot/test-windows-installer.ps1" -Installer $installer -Package $package `
        -PreviousInstaller $PreviousInstaller -TestAllUsers:$TestAllUsers
    if ($Configuration -eq 'debug') { return }

    $standalone = Join-Path $out "$name-x64.exe"
    Copy-Item (Join-Path $package 'opclook.exe') -Destination $standalone
    $notices = Join-Path $out 'THIRD-PARTY-LICENSES.html'
    Copy-Item (Join-Path $package 'THIRD-PARTY-LICENSES.html') -Destination $notices
    $portable = Join-Path $out "$name-Portable-x64.zip"
    $files = @(Get-ChildItem -LiteralPath $package -File -Recurse | Sort-Object FullName)
    if (Test-Path -LiteralPath $portable) { Remove-Item -LiteralPath $portable }
    $zip = [IO.Compression.ZipFile]::Open($portable, 'Create')
    try {
        foreach ($file in $files) {
            $entryName = [IO.Path]::GetRelativePath($package, $file.FullName).Replace('\', '/')
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file.FullName, $entryName)
        }
    } finally { $zip.Dispose() }
    # Match the entire ZIP to the same files as Setup, including post-signing hashes.
    $zip = [IO.Compression.ZipFile]::OpenRead($portable)
    try {
        if ($zip.Entries.Count -ne $files.Count) { throw 'Unexpected portable ZIP contents' }
        foreach ($file in $files) {
            $entryName = [IO.Path]::GetRelativePath($package, $file.FullName).Replace('\', '/')
            $entry = $zip.GetEntry($entryName)
            if (!$entry) { throw "Missing ZIP entry: $entryName" }
            $stream = $entry.Open()
            try { $hash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if ($hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) { throw "ZIP mismatch: $entryName" }
        }
    } finally { $zip.Dispose() }
    $checksums = foreach ($path in @($standalone, $installer, $portable, $notices)) {
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $([IO.Path]::GetFileName($path))"
    }
    $checksums | Set-Content -Encoding ascii -Path (Join-Path $out 'SHA256SUMS.txt')
    $checksums | Write-Host
} finally {
    if ($work) { Remove-Item -LiteralPath $work -Recurse -Force }
    Pop-Location
}
