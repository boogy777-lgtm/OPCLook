#Requires -Version 7.0
# Run only on a clean Windows x64 test machine. Use the actual default install
# directories so that a broken scope switch cannot be masked by a /DIR override.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Package,
    [string]$PreviousInstaller,
    [switch]$TestAllUsers
)
$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell to check the native uninstall registry' }

function Invoke-SetupCheck([string]$Exe, [string[]]$Options, [switch]$Uninstall, [switch]$Update) {
    $silent = @('/SUPPRESSMSGBOXES', '/NORESTART')
    if ($Update) { $silent += '/SILENT', '/NOCLOSEAPPLICATIONS', '/SP-' } else { $silent += '/VERYSILENT' }
    Write-Host "Running $Exe $silent $Options"
    # The uninstaller removes its own directory in a child process. Setup
    # itself must return even if a regression leaves the GUI running.
    $process = Start-Process -FilePath $Exe -ArgumentList ($silent + $Options) -Wait:$Uninstall -PassThru
    if (!$process.WaitForExit(180000)) { throw "Timeout waiting for $Exe" }
    if ($process.ExitCode -ne 0) { throw "$Exe failed with code $($process.ExitCode)" }
}

function Assert-ClientStopped([string]$Path) {
    if (Get-Process -Name opclook -ErrorAction SilentlyContinue | Where-Object Path -eq $Path) {
        throw 'Silent setup launched the client'
    }
}

function Assert-Shortcut([string]$Path, [string]$Target) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Missing shortcut: $Path" }
    $shell = New-Object -ComObject WScript.Shell
    if ($shell.CreateShortcut($Path).TargetPath -ne $Target) { throw "Wrong shortcut target: $Path" }
}

$key = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\OPCLook_is1'
$user = @{
    Mode = '/CURRENTUSER'
    Environment = 'HKCU:\Environment'
    App = Join-Path $env:LOCALAPPDATA 'Programs\OPCLook'
    Registration = "HKCU:\$key"
    Menu = Join-Path ([Environment]::GetFolderPath('Programs', 'DoNotVerify')) 'OPCLook.lnk'
    Desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory', 'DoNotVerify')) 'OPCLook.lnk'
}
$machine = @{
    Mode = '/ALLUSERS'
    Environment = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
    App = Join-Path $env:ProgramFiles 'OPCLook'
    Registration = "HKLM:\$key"
    Menu = Join-Path ([Environment]::GetFolderPath('CommonPrograms', 'DoNotVerify')) 'OPCLook.lnk'
    Desktop = Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory', 'DoNotVerify')) 'OPCLook.lnk'
}

function Assert-CleanScope($Scope) {
    foreach ($path in $Scope.App, $Scope.Registration, $Scope.Menu, $Scope.Desktop) {
        if (Test-Path -LiteralPath $path) { throw "Expected a clean test machine. Found $path" }
    }
}

# Compare the raw registry value (including %VAR% references) and its type.
# The process environment is stale after Setup changes PATH.
function Get-PathSnapshot($Scope) {
    if (!(Test-Path -LiteralPath $Scope.Environment)) { return @{} }
    $key = Get-Item -LiteralPath $Scope.Environment
    try {
        $value = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
        if ($null -eq $value) { return @{} }
        return @{ Value = $value; Kind = $key.GetValueKind('Path') }
    } finally { $key.Dispose() }
}

function Assert-PathEntry($Scope, [switch]$Enabled) {
    $current = Get-PathSnapshot $Scope
    if ($Enabled) {
        $entries = [Environment]::ExpandEnvironmentVariables([string]$current.Value) -split ';'
        $matchesApp = @($entries | Where-Object { $_.Trim().Trim('"').TrimEnd('\') -eq $Scope.App })
        if ($matchesApp.Count -ne 1) { throw "Expected one PATH entry for $($Scope.App)" }
    } elseif ($current.Value -cne $Scope.Before.Value) {
        throw "Unexpected PATH change under $($Scope.Environment)"
    }
    if ((!$Enabled -or $null -ne $Scope.Before.Kind) -and $current.Kind -ne $Scope.Before.Kind) {
        throw "PATH type changed under $($Scope.Environment)"
    }
}

function Assert-Installation($Scope, $Other, [switch]$Cli, [switch]$Helper, [switch]$Docs,
                             [switch]$Desktop, [switch]$AddToPath) {
    $app = $Scope.App
    $exe = Join-Path $app 'opclook.exe'
    Assert-ClientStopped $exe
    Assert-CleanScope $Other
    Assert-PathEntry $Other
    Assert-PathEntry $Scope -Enabled:$AddToPath
    Assert-Shortcut $Scope.Menu $exe
    if ($Desktop) { Assert-Shortcut $Scope.Desktop $exe }
    elseif (Test-Path -LiteralPath $Scope.Desktop) { throw 'Desktop shortcut must be opt-in' }
    foreach ($path in $Scope.Registration, "$app\unins000.exe", "$app\unins000.dat") {
        if (!(Test-Path -LiteralPath $path)) { throw "Missing installation record: $path" }
    }
    if ($Docs) {
        $config = Get-Content -Raw -LiteralPath "$app\docs\opencode.jsonc" | ConvertFrom-Json
        $server = $config.mcp.servers.opclook
        if (!$config.experimental.mcp_apps -or !$server.codemode -or $server.command[1] -ne 'mcp') {
            throw 'Invalid OPCLook Live Monitor configuration'
        }
    }
    foreach ($file in Get-ChildItem -LiteralPath $Package -File -Recurse) {
        $relative = [IO.Path]::GetRelativePath($Package, $file.FullName)
        $expected = switch -Wildcard ($relative) {
            'opclook-cli.exe'       { $Cli }
            'opclook-nethelper.exe' { $Helper }
            'nethelper.manifest'    { $Helper }
            'README.md'             { $Docs }
            'docs\*'                { $Docs }
            default                 { $true }
        }
        $copy = Join-Path $app $relative
        if (!$expected) {
            if (Test-Path -LiteralPath $copy) { throw "Unselected component left behind: $copy" }
        } elseif ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
            throw "Installed file does not match the release payload: $copy"
        }
    }
}

# Only start the GUI in a disposable hosted VM. Never stop an unrelated process.
function Test-UpdateRestart([string]$Exe) {
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { return }
    if (Get-Process -Name opclook -ErrorAction SilentlyContinue) { throw 'Client already running' }
    Invoke-SetupCheck $Installer @('/RESTART=1') -Update
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        $client = Get-Process -Name opclook -ErrorAction SilentlyContinue | Where-Object Path -eq $Exe | Select-Object -First 1
        if ($client) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if (!$client) { throw 'Explicit restart did not launch the installed client' }
    if (!$client.CloseMainWindow() -or !$client.WaitForExit(5000)) { $client.Kill() }
    if (!$client.WaitForExit(5000)) { throw 'Restarted client did not exit' }
}

function Remove-TestInstallation($Scope, $Other) {
    $uninstaller = Join-Path $Scope.App 'unins000.exe'
    if (Test-Path -LiteralPath $uninstaller) { Invoke-SetupCheck $uninstaller @() -Uninstall }
    Assert-CleanScope $Scope
    Assert-CleanScope $Other
    Assert-PathEntry $Scope
    Assert-PathEntry $Other
}

function Test-InstallScope($Scope, $Other) {
    Assert-CleanScope $Scope
    Assert-CleanScope $Other
    $app = $Scope.App
    $exe = Join-Path $app 'opclook.exe'
    Write-Host "Testing $($Scope.Mode) in $app"
    if ($PreviousInstaller) {
        try {
            Invoke-SetupCheck $PreviousInstaller @($Scope.Mode, '/TASKS=desktopicon')
            Assert-Shortcut $Scope.Desktop $exe
            # Verify that Setup recreates a remembered shortcut, not just that the old one survived.
            Remove-Item -LiteralPath $Scope.Desktop
            Invoke-SetupCheck $Installer @() -Update
            Assert-Installation $Scope $Other -Cli -Helper -Docs -Desktop
        } finally { Remove-TestInstallation $Scope $Other }
    }

    $marker = Join-Path $app "docs\test-$([guid]::NewGuid()).txt"
    try {
        Invoke-SetupCheck $Installer @($Scope.Mode)
        Assert-Installation $Scope $Other -Cli -Helper -Docs
        & (Join-Path $app 'opclook-cli.exe') --help
        if ($LASTEXITCODE -ne 0) { throw 'Installed CLI did not start' }

        if ($Scope.Mode -eq '/CURRENTUSER') { Set-Content -LiteralPath $marker -Value 'preserve' }
        Invoke-SetupCheck $Installer @('/TYPE=minimal')
        Assert-Installation $Scope $Other
        if ($Scope.Mode -eq '/CURRENTUSER' -and (Get-Content -LiteralPath $marker) -ne 'preserve') {
            throw 'Deselecting documentation changed a user file'
        }

        Invoke-SetupCheck $Installer @('/COMPONENTS=main,cli', '/TASKS=desktopicon,addtopath')
        Assert-Installation $Scope $Other -Cli -Desktop -AddToPath
        Invoke-SetupCheck $Installer @() -Update
        Assert-Installation $Scope $Other -Cli -Desktop -AddToPath
        Invoke-SetupCheck $Installer @('/COMPONENTS=main,nethelper', '/MERGETASKS=!desktopicon')
        Assert-Installation $Scope $Other -Helper

        Invoke-SetupCheck $Installer @('/TYPE=full', '/TASKS=desktopicon,addtopath')
        Assert-Installation $Scope $Other -Cli -Helper -Docs -Desktop -AddToPath
        if ($Scope.Mode -eq '/CURRENTUSER') { Test-UpdateRestart $exe }
    } finally {
        if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
        Remove-TestInstallation $Scope $Other
    }
    Write-Host "Installer verification passed for $($Scope.Mode)"
}

# Exercise an existing user-owned entry only on a disposable runner. The
# uninstaller must leave the spelling, type and original separator intact.
function Test-ExistingPath {
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { return }
    Assert-CleanScope $user
    Assert-CleanScope $machine
    $before = $user.Before
    $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $envKey.SetValue('Path', "$($before.Value);%LOCALAPPDATA%\Programs\OPCLook\", 'ExpandString')
        $user.Before = Get-PathSnapshot $user
        try {
            Invoke-SetupCheck $Installer @('/CURRENTUSER', '/COMPONENTS=main,cli', '/TASKS=addtopath')
            Assert-Installation $user $machine -Cli -AddToPath
            Assert-PathEntry $user
        } finally { Remove-TestInstallation $user $machine }
    } finally {
        if ($null -eq $before.Kind) { $envKey.DeleteValue('Path', $false) }
        else { $envKey.SetValue('Path', $before.Value, $before.Kind) }
        $envKey.Dispose()
        $user.Before = $before
    }
}

$user.Before = Get-PathSnapshot $user
$machine.Before = Get-PathSnapshot $machine
Test-InstallScope $user $machine
Test-ExistingPath
if ($TestAllUsers) { Test-InstallScope $machine $user }
