#requires -Version 7.3
# Exercise real out-of-process COM activation on a disposable Windows VM.
# OPC Foundation MIT source, including its proxy/stubs, stays in RUNNER_TEMP.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$IsWindows -or !$env:RUNNER_TEMP -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:RUNNER_ARCH -ne 'X64' -or ![Environment]::Is64BitProcess -or
    $env:CARGO_BUILD_TARGET -ne 'x86_64-pc-windows-msvc') {
    throw 'Only run DA mock registration on GitHub-hosted Windows x64 CI.'
}

function Invoke-Registration([string]$File, [string[]]$Arguments) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru
    if (!$process.WaitForExit(30000)) {
        $process.Kill()
        throw "$File $Arguments timed out"
    }
    if ($process.ExitCode -ne 0) {
        throw "$File $Arguments failed with exit code $($process.ExitCode)"
    }
}

function Add-Da3Interfaces([string]$Directory) {
    # The upstream sample base classes already implement these interfaces.
    # Expose them via the test classes' QueryInterface tables in the CI copy.
    $entries = @{
        'COpcTestServer.h' = @('IOPCBrowse', 'IOPCItemIO')
        'COpcTestGroup.h' = @('IOPCSyncIO2', 'IOPCAsyncIO3', 'IOPCGroupStateMgt2', 'IOPCItemSamplingMgt')
    }
    foreach ($header in $entries.Keys) {
        $path = Join-Path $Directory $header
        $code = Get-Content -Raw -LiteralPath $path
        $marker = 'OPC_END_INTERFACE_TABLE()'
        if (!$code.Contains($marker)) { throw "Missing COM table in $header" }
        $rows = $entries[$header] | ForEach-Object { "OPC_INTERFACE_ENTRY($_)" }
        Set-Content -LiteralPath $path -Value $code.Replace($marker, (($rows + $marker) -join "`n    "))
    }
    $path = Join-Path $Directory 'OpcTestServer.cpp'
    $code = Get-Content -Raw -LiteralPath $path
    $da2 = 'OPC_CATEGORY_TABLE_ENTRY(OpcTestServer_x64, CATID_OPCDAServer20, OPC_CATEGORY_DESCRIPTION_DA20)'
    if (!$code.Contains($da2)) { throw 'Missing x64 DA 2 category' }
    $da3 = $da2.Replace('Server20', 'Server30').Replace('DA20', 'DA30')
    Set-Content -LiteralPath $path -Value $code.Replace($da2, "$da2`n    $da3")
}

$revision = 'efe0d1d1ea86a8a727bf26a501a261765e836766'
$upstream = 'https://github.com/OPCF-Members/OPC-Classic-CoreComponents.git'
$progId = 'OPC.OpcTestServer_x64.1'
if ([Type]::GetTypeFromProgID($progId)) { throw "$progId is already registered" }
# The sample's command-line parser treats a hyphen in its own path as a flag.
$root = Join-Path $env:RUNNER_TEMP ("opc" + [guid]::NewGuid().ToString('N'))
$source = Join-Path $root 'source'
$sample = Join-Path $source 'Source\Test\TestServer'
$build = Join-Path $root 'build'
$bin = Join-Path $build 'Release'
$server = Join-Path $bin 'OpcTestServer_x64.exe'
$proxies = @()
$failed = @()
try {
    git init --quiet $source
    git -C $source fetch --quiet --depth 1 $upstream $revision
    git -C $source checkout --quiet --detach $revision
    cmake -S $source -B $build -A x64 -T v143
    cmake --build $build --config Release --target opccomn_ps opcproxy OpcTestServer --parallel 2
    foreach ($name in 'opccomn_ps.dll', 'opcproxy.dll') {
        $dll = Join-Path $bin $name
        Invoke-Registration regsvr32.exe @('/s', "`"$dll`"")
        $proxies = @($dll) + $proxies
    }

    # Use the same class ID sequentially. Release the first server before
    # relinking it, and independently check the actual interfaces each time.
    foreach ($profile in '2', '3') {
        Write-Host "External OPC DA $profile mock ($progId, OPCF $revision)"
        if ($profile -eq '3') {
            Add-Da3Interfaces $sample
            cmake --build $build --config Release --target OpcTestServer --parallel 2
        }
        # The sample checks for the attribute's presence, even if set to false.
        $config = Get-Content -Raw -LiteralPath (Join-Path $sample 'OpcTestServer.config.xml')
        $config = $config.Replace(' AllowEveryoneAccess="true"', '')
        if ($config.Contains('AllowEveryoneAccess')) { throw 'Unexpected OPCF access configuration' }
        Set-Content -LiteralPath (Join-Path $bin 'OpcTestServer_x64.config.xml') -Value $config
        try {
            Invoke-Registration $server '/RegServer'
            $env:DA_TEST_PROGID = $progId
            $env:DA_TEST_ITEM_ID = 'Test/Int32'
            $env:DA_TEST_HOST = $null
            $env:DA_TEST_SUBSCRIBE = '1'
            $env:OPCLOOK_DA_MOCK = $profile
            foreach ($suite in 'da_mock_interfaces', 'da_live') {
                try {
                    $expected = if ($suite -eq 'da_mock_interfaces') { 1 } else { 2 }
                    cargo test --locked -p opclook-backend --test $suite -- --ignored --test-threads=1 --nocapture --color never |
                        Tee-Object -Variable testOutput
                    if (!($testOutput -match "^test result: ok\. $expected passed;")) {
                        throw "Expected $expected passing tests"
                    }
                } catch {
                    Write-Warning "DA $profile $suite failed. $_"
                    $failed += "DA $profile $suite"
                }
            }
        } finally {
            # A failed client may have left a COM server alive. Only stop our copy.
            try {
                Get-Process -Name OpcTestServer_x64 -ErrorAction SilentlyContinue |
                    Where-Object { $_.Path -eq $server } |
                    ForEach-Object {
                        if (!$_.HasExited) { $_.Kill() }
                        if (!$_.WaitForExit(10000)) { throw "Still running: $server" }
                    }
            } finally {
                Invoke-Registration $server '/UnRegServer'
            }
        }
    }
} finally {
    foreach ($dll in $proxies) {
        try {
            Invoke-Registration regsvr32.exe @('/s', '/u', "`"$dll`"")
        } catch {
            Write-Warning "Failed to unregister $dll. $_"
            $failed += "unregister $dll"
        }
    }
    if (Test-Path -LiteralPath $root) { Remove-Item -Recurse -Force -LiteralPath $root }
}
if ($failed) { throw "Failed DA checks: $($failed -join ', ')" }
