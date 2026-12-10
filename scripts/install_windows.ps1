# Build the Windows client from source and install it for local testing, as
# the NSIS installer does:
#   - per-user install to %LOCALAPPDATA%\Syncden (no admin / UAC)
#   - GUI (Syncden.exe) and daemon (syncdend.exe) side by side; the GUI finds
#     the daemon next to its own executable, then on PATH
#   - a Start Menu shortcut pointing directly at Syncden.exe
#
# The daemon uses the managed relay unless SYNCDEN_RELAY_URL is set in the
# environment it starts with; this script sets nothing.
#
# Keep this file ASCII-only: Windows PowerShell 5.1 reads a UTF-8 script with
# no BOM as Windows-1252, where non-ASCII characters break string parsing.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\install_windows.ps1 [-NoBuild]

param(
    [switch]$NoBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir  = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoDir    = Split-Path -Parent $ScriptDir
$DesktopDir = Join-Path $RepoDir "desktop"      # Cargo workspace root (Cargo.toml + shared target\)
$TauriDir   = Join-Path $DesktopDir "tauri-app"
$Icon       = Join-Path $TauriDir "src-tauri\icons\icon.ico"

$InstallDir   = Join-Path $env:LOCALAPPDATA "Syncden"
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"

# -- Build --
if (-not $NoBuild) {
    Write-Host "[1/3] Building Rust daemon (syncdend) -- release"
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Host "cargo not found (install Rust: https://rustup.rs)"; exit 1
    }
    # The managed relay URL is a contract constant; nothing is baked at build
    # time.
    cargo build --release --manifest-path (Join-Path $DesktopDir "Cargo.toml") -p syncdend
    if ($LASTEXITCODE -ne 0) { Write-Host "daemon build failed"; exit 1 }

    Write-Host "[2/3] Building Tauri GUI -- release (--no-bundle)"
    if (-not (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        Write-Host "pnpm not found (install: https://pnpm.io)"; exit 1
    }
    Push-Location $TauriDir
    pnpm install --frozen-lockfile
    if ($LASTEXITCODE -ne 0) { Pop-Location; Write-Host "pnpm install failed"; exit 1 }
    pnpm tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { Pop-Location; Write-Host "Tauri build failed"; exit 1 }
    Pop-Location
} else {
    Write-Host "[1/3] Skipping build (-NoBuild) -- reusing existing artifacts"
}

$DaemonBin = Join-Path $DesktopDir "target\release\syncdend.exe"
$GuiBin    = Join-Path $DesktopDir "target\release\syncden-tauri.exe"
if (-not (Test-Path $DaemonBin)) { Write-Host "syncdend.exe not found at $DaemonBin (run without -NoBuild)"; exit 1 }
if (-not (Test-Path $GuiBin))    { Write-Host "GUI binary not found at $GuiBin (run without -NoBuild)"; exit 1 }

# -- Install --
Write-Host "[3/3] Installing to $InstallDir"
if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir | Out-Null
}

# Stop running instances so their .exe files are not locked (mirrors what an
# installer does). Stop the GUI first, then the daemon it spawned; the freshly
# installed GUI respawns the daemon on next launch.
foreach ($proc in @("Syncden", "syncden-tauri", "syncdend")) {
    $running = Get-Process -Name $proc -ErrorAction SilentlyContinue
    if ($running) {
        Write-Host "      Stopping running $proc (PID $($running.Id -join ', '))"
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
    }
}
# Give the OS a moment to release the file handles before overwriting.
Start-Sleep -Milliseconds 500

Copy-Item -Force $GuiBin    (Join-Path $InstallDir "Syncden.exe")
Copy-Item -Force $DaemonBin (Join-Path $InstallDir "syncdend.exe")
if (Test-Path $Icon) {
    Copy-Item -Force $Icon (Join-Path $InstallDir "icon.ico")
}

# The shortcut starts the app directly, so a launch.vbs wrapper left in the
# install directory is removed.
$StaleVbs = Join-Path $InstallDir "launch.vbs"
if (Test-Path $StaleVbs) { Remove-Item -Force $StaleVbs }

# Start Menu shortcut -> Syncden.exe directly (like the NSIS installer).
$ShortcutPath = Join-Path $StartMenuDir "Syncden.lnk"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = (Join-Path $InstallDir "Syncden.exe")
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.Description = "End-to-end encrypted file sync"
if (Test-Path $Icon) {
    $Shortcut.IconLocation = Join-Path $InstallDir "icon.ico"
}
$Shortcut.Save()

Write-Host ""
Write-Host "=== Installed Syncden (Windows / Tauri) ==="
Write-Host "  GUI:      $InstallDir\Syncden.exe"
Write-Host "  Daemon:   $InstallDir\syncdend.exe"
Write-Host "  Shortcut: $ShortcutPath"
if (-not [string]::IsNullOrEmpty($env:SYNCDEN_RELAY_URL)) {
    Write-Host "  Relay:    $env:SYNCDEN_RELAY_URL (SYNCDEN_RELAY_URL override for this shell only)"
} else {
    Write-Host "  Relay:    the managed relay pinned in syncdend"
}
Write-Host "  Launch from the Start Menu shortcut or Syncden.exe -- both reach the managed relay."
Write-Host "  Closing the window does not stop sync. If an older syncdend is running, the GUI reuses it."
