#Requires -Version 7.0
# Run only on a clean Windows x64 test machine. Use the actual default install
# directories so that a broken scope switch cannot be masked by a /DIR override.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Package,
    [switch]$TestAllUsers
)
$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell to check the native uninstall registry' }
$silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')

function Invoke-SetupCheck([string]$Exe, [string[]]$Options, [switch]$Uninstall) {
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
    App = Join-Path $env:LOCALAPPDATA 'Programs\OPCLook'
    Registration = "HKCU:\$key"
    Menu = Join-Path ([Environment]::GetFolderPath('Programs', 'DoNotVerify')) 'OPCLook.lnk'
    Desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory', 'DoNotVerify')) 'OPCLook.lnk'
}
$machine = @{
    Mode = '/ALLUSERS'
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

function Test-InstallScope($Scope, $Other) {
    Assert-CleanScope $Scope
    Assert-CleanScope $Other
    $app = $Scope.App
    $exe = Join-Path $app 'opclook.exe'
    $uninstaller = Join-Path $app 'unins000.exe'
    Write-Host "Testing $($Scope.Mode) in $app"
    try {
        Invoke-SetupCheck $Installer @($Scope.Mode)
        Assert-ClientStopped $exe
        if (Test-Path -LiteralPath $Scope.Desktop) { throw 'Desktop shortcut must be opt-in' }
        Assert-Shortcut $Scope.Menu $exe
        foreach ($file in Get-ChildItem -LiteralPath $Package -File -Recurse) {
            $copy = Join-Path $app ([IO.Path]::GetRelativePath($Package, $file.FullName))
            if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
                throw "Installed file does not match the release payload: $copy"
            }
        }
        & (Join-Path $app 'opclook-cli.exe') --help
        if ($LASTEXITCODE -ne 0) { throw 'Installed CLI did not start' }

        # Like an update from the client, the second run supplies no scope.
        Invoke-SetupCheck $Installer @('/TASKS=desktopicon')
        Assert-ClientStopped $exe
        Assert-CleanScope $Other
        Assert-Shortcut $Scope.Desktop $exe
        Assert-Shortcut $Scope.Menu $exe
        foreach ($path in $Scope.Registration, $uninstaller, (Join-Path $app 'unins000.dat')) {
            if (!(Test-Path -LiteralPath $path)) { throw "Missing installation record: $path" }
        }
    } finally {
        if (Test-Path -LiteralPath $uninstaller) { Invoke-SetupCheck $uninstaller @() -Uninstall }
    }
    Assert-CleanScope $Scope
    Write-Host "Installer verification passed for $($Scope.Mode)"
}

Test-InstallScope $user $machine
if ($TestAllUsers) { Test-InstallScope $machine $user }
