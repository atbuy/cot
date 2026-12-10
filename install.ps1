# install.ps1 - install cot on Windows from GitHub Releases
#
#   irm https://raw.githubusercontent.com/atbuy/cot/main/install.ps1 | iex
#
# To pass options, run it as a script block:
#
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/atbuy/cot/main/install.ps1))) -Version v0.4.0
#
# Options:
#   -Version <tag>   Install a specific release. Default: latest
#   -Hotkey <keys>   Shortcut key that starts cot, such as "CTRL+ALT+S".
#                    Default: "CTRL+F12". Pass "" for none.
#   -Uninstall       Remove cot, its shortcut and its PATH entry
param(
    [string]$Version = "",
    [string]$Hotkey = "CTRL+F12",
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
# The progress bar slows downloads down a lot in Windows PowerShell.
$ProgressPreference = "SilentlyContinue"

$Repo = "atbuy/cot"
$Asset = "cot-windows-x86_64.zip"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\cot"
$BinDir = Join-Path $InstallDir "bin"
$Exe = Join-Path $BinDir "cot.exe"
$ShortcutPath = Join-Path ([Environment]::GetFolderPath("Programs")) "cot.lnk"

function Get-UserPath {
    $path = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($path) { @($path -split ";" | Where-Object { $_ }) } else { @() }
}

function Set-UserPath([string[]]$Entries) {
    [Environment]::SetEnvironmentVariable("Path", ($Entries -join ";"), "User")
}

function Remove-Installation {
    if (Test-Path $InstallDir) {
        try {
            Remove-Item -Recurse -Force $InstallDir
        } catch {
            throw "Could not remove $InstallDir. Close cot if it is running, then try again."
        }
    }
}

if ($Uninstall) {
    Remove-Installation
    if (Test-Path $ShortcutPath) { Remove-Item -Force $ShortcutPath }
    Set-UserPath (Get-UserPath | Where-Object { $_ -ne $BinDir })
    Write-Host "cot is uninstalled. Your settings stay in $env:LOCALAPPDATA\cot until you delete them."
    return
}

# x64 builds also run on ARM64 Windows, under emulation.
if (-not [Environment]::Is64BitOperatingSystem) {
    throw "There is no prebuilt release for 32-bit Windows."
}

if (-not $Version) {
    $Version = (Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest").tag_name
}

$Work = Join-Path ([IO.Path]::GetTempPath()) "cot-install-$PID"
New-Item -ItemType Directory -Path $Work | Out-Null
try {
    $Base = "https://github.com/$Repo/releases/download/$Version"
    $Archive = Join-Path $Work $Asset
    $Checksums = Join-Path $Work "checksums.txt"
    Write-Host "Downloading cot $Version..."
    Invoke-WebRequest "$Base/$Asset" -OutFile $Archive -UseBasicParsing
    Invoke-WebRequest "$Base/checksums.txt" -OutFile $Checksums -UseBasicParsing

    $Line = Get-Content $Checksums | Where-Object { (($_ -split "\s+", 2)[1] -replace "^\*", "") -eq $Asset }
    if (-not $Line) { throw "No checksum published for $Asset." }
    $Expected = ($Line -split "\s+")[0]
    if ((Get-FileHash $Archive -Algorithm SHA256).Hash -ne $Expected) {
        throw "Checksum mismatch for $Asset, not installing it."
    }

    Expand-Archive $Archive -DestinationPath $Work
    # Piping makes PowerShell wait for a GUI program and collect its output.
    $Output = & (Join-Path $Work "cot\bin\cot.exe") version | Out-String
    if ($LASTEXITCODE -ne 0) { throw "The downloaded cot does not run: $Output" }

    Remove-Installation
    Copy-Item -Recurse (Join-Path $Work "cot") $InstallDir
} finally {
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}

# A shortcut key only works on a shortcut in the Start menu or on the desktop.
$Shell = New-Object -ComObject WScript.Shell
$Shortcut = $Shell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = $Exe
$Shortcut.WorkingDirectory = $BinDir
$Shortcut.Description = "Take a screenshot"
$Shortcut.Hotkey = $Hotkey
$Shortcut.Save()

$UserPath = Get-UserPath
if ($UserPath -notcontains $BinDir) {
    Set-UserPath ($UserPath + $BinDir)
    Write-Host "Added $BinDir to your PATH. Open a new terminal to use it."
}

Write-Host "Installed cot $Version to $InstallDir"
if ($Hotkey) {
    Write-Host "Press $Hotkey to take a screenshot."
} else {
    Write-Host "Start cot from the Start menu, or set a shortcut key in the properties of its Start menu entry."
}
