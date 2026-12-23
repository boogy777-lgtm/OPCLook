#Requires -Version 7.0
param([Parameter(Mandatory)][string]$Package)
$ErrorActionPreference = 'Stop'
$manifest = Join-Path $PSScriptRoot '../Cargo.toml'
$output = Join-Path $Package 'THIRD-PARTY-LICENSES.html'

# Resolve the locked sources first. cargo-about should use the same local files,
# without making independent requests to upstream license servers.
$json = cargo metadata --format-version 1 --locked --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw 'Cannot locate locked dependency notices' }
$packages = ($json | ConvertFrom-Json -AsHashtable).packages
cargo about generate --fail --workspace --frozen --manifest-path $manifest `
    -c "$PSScriptRoot/about.toml" -o $output "$PSScriptRoot/about.hbs"
if ($LASTEXITCODE -ne 0) { throw 'cargo-about failed to generate the license report' }

# cargo-about falls back to an MIT placeholder for workspace-level licenses
# and some nonstandard license files. Include the originals from Cargo's checkout.
function Read-Notice([string]$Crate, [string]$File) {
    $source = $packages | Where-Object name -eq $Crate | Select-Object -First 1
    $path = Join-Path (Split-Path -Parent $source.manifest_path) $File
    $text = Get-Content -LiteralPath $path -Raw -Encoding utf8
    if ([string]::IsNullOrWhiteSpace($text)) { throw "Empty license file for $Crate in $path" }
    "<h3>$Crate · $([IO.Path]::GetFileName($File))</h3><pre>$([Net.WebUtility]::HtmlEncode($text))</pre>"
}

$notices = @(
    Read-Notice 'opclook' 'LICENSE'
    Read-Notice 'rune' '../../LICENSE'
    Read-Notice 'rune' '../../THIRD_PARTY_NOTICES.md'
    Read-Notice 'rune-a11y' 'THIRD_PARTY_NOTICES.md'
    Read-Notice 'opc_classic_types' '../LICENSE'
    Read-Notice 'opc_classic_types' '../NOTICE'
    Read-Notice 'windows' 'license-mit'
    Read-Notice 'chrono' 'LICENSE.txt'
    Read-Notice 'libm' 'LICENSE.txt'
)
$html = Get-Content -LiteralPath $output -Raw -Encoding utf8
foreach ($required in '<!-- UPSTREAM_NOTICES -->', 'Inter Project Authors', 'IBM Corp.', 'async-opcua-client', 'opc_da_bindings') {
    if (!$html.Contains($required)) { throw "Missing entry in license report: $required" }
}
$html.Replace('<!-- UPSTREAM_NOTICES -->', ($notices -join "`n")) | Set-Content -LiteralPath $output -Encoding utf8
