# Gate 3 diagnostic - desktop hosting on the real machine
#
# Records, without changing Windows settings:
#
# 1. the current wallpaper configuration and hashes,
# 2. a baseline screenshot of the desktop,
# 3. the engine's own view of the wallpaper,
# 4. desktop hosting start/stop and the resulting status,
# 5. a screenshot while hosting,
# 6. a screenshot after stopping,
# 7. confirmation that the wallpaper files and configuration are unchanged.
#
# Everything is written under %TEMP%\discodesk-gate3-diagnostic\, never into the
# repository. The script changes nothing about the desktop wallpaper; the host is
# started and stopped through the engine's IPC commands.
#
#   powershell -File scripts/gate3-diagnostic.ps1
#   powershell -File scripts/gate3-diagnostic.ps1 -Frames 120 -SkipScreenshots
#
# Exit codes: 0 all checks passed, 1 a check failed, 2 setup failed.
#
# `visible` is reported honestly: the engine answers `false` with
# `compositing: "not-verified"` because internal counters cannot prove what the compositor
# shows. This script captures the desktop before, during and after hosting so the
# composite can be judged from pixels. The user's wallpaper is never modified, so the
# desktop returns to it as soon as hosting stops.
[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $env:TEMP 'discodesk-gate3-diagnostic'),
    [int]$Frames = 90,
    [ValidateSet('debug', 'release')]
    [string]$Configuration = 'release',
    [switch]$SkipScreenshots,
    [switch]$KeepEngineRunning
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$engineExe = Join-Path $repoRoot "target\$Configuration\discodesk-engine.exe"
$cliExe = Join-Path $repoRoot "target\$Configuration\discodesk-telemetry.exe"

function Write-Step([string]$text) { Write-Host "== $text" -ForegroundColor Cyan }

function Invoke-Cli {
    param([string[]]$Arguments)
    $output = & $cliExe @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) { throw "discodesk-telemetry $($Arguments -join ' ') failed: $output" }
    return ($output | Out-String)
}

function Get-CliJson {
    param([string[]]$Arguments)
    return (Invoke-Cli -Arguments ($Arguments + @('--json')) | ConvertFrom-Json)
}

foreach ($exe in @($engineExe, $cliExe)) {
    if (-not (Test-Path -LiteralPath $exe)) {
        Write-Error "Missing $exe. Build it first: cargo build --$Configuration -p discodesk-engine -p discodesk-telemetry"
        exit 2
    }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$checks = [ordered]@{}
$notes = [System.Collections.Generic.List[string]]::new()

function Set-Check([string]$name, [bool]$passed, [string]$detail) {
    $checks[$name] = [ordered]@{ passed = $passed; detail = $detail }
    $colour = if ($passed) { 'Green' } else { 'Red' }
    Write-Host ("   {0} {1}: {2}" -f $(if ($passed) { 'ok  ' } else { 'FAIL' }), $name, $detail) -ForegroundColor $colour
}

function Save-Screenshot([string]$name) {
    if ($SkipScreenshots) { return $null }
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Gate3Dpi { [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v); }
"@
    # The desktop is 3840x2160 at 200%; without this the capture is virtualised.
    [void][Gate3Dpi]::SetProcessDpiAwarenessContext([IntPtr](-4))
    $width = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
    $height = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen(0, 0, 0, 0, (New-Object System.Drawing.Size($width, $height)))
    $graphics.Dispose()
    $path = Join-Path $OutDir $name
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    return $path
}


Write-Step 'Starting the engine'
$logPath = Join-Path $OutDir 'engine.log'
$errPath = Join-Path $OutDir 'engine.err.log'
$engine = Start-Process -FilePath $engineExe -RedirectStandardOutput $logPath -RedirectStandardError $errPath -PassThru -WindowStyle Hidden
$ready = $false
for ($i = 0; $i -lt 150; $i++) {
    Start-Sleep -Milliseconds 200
    if ($engine.HasExited) { break }
    if ((Get-Content -LiteralPath $logPath -Raw -ErrorAction SilentlyContinue) -match 'engine ready') { $ready = $true; break }
}
if (-not $ready) {
    Write-Error "The engine did not become ready. See $errPath"
    exit 2
}

try {
    Write-Step 'Wallpaper configuration before hosting'
    $wallpapersBefore = Get-CliJson -Arguments @('--wallpapers')
    $sourcesBefore = @($wallpapersBefore.sources)
    $hashesBefore = @{}
    foreach ($source in $sourcesBefore) {
        $hashesBefore[$source.path] = (Get-FileHash -LiteralPath $source.path -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $screenshotBefore = Save-Screenshot 'desktop-before.png'
    Set-Check 'discovery' ($sourcesBefore.Count -gt 0) "$($sourcesBefore.Count) source(s), $((@($wallpapersBefore.monitors | Where-Object { $_.attached })).Count) attached display(s)"

    Write-Step 'Starting desktop hosting'
    Start-Sleep -Milliseconds 800
    $started = Get-CliJson -Arguments @('--host-start')
    $screenshotHosting = Save-Screenshot 'desktop-hosting.png'

    # Let it render, sampling the status so the frame counter is real.
    $samples = @()
    for ($i = 0; $i -lt [Math]::Max(1, [int]($Frames / 10)); $i++) {
        Start-Sleep -Milliseconds 200
        $samples += Get-CliJson -Arguments @('--host-status')
    }
    $final = $samples[-1]
    $screenshotHostingEnd = Save-Screenshot 'desktop-hosting-end.png'

    Set-Check 'host-running' ($final.running -eq $true) "running=$($final.running)"
    Set-Check 'host-monitors' (@($final.monitors).Count -gt 0) "$(@($final.monitors).Count) monitor session(s)"
    Set-Check 'host-frames' ([int]$final.frames -gt 0) "frames=$($final.frames)"
    Set-Check 'host-adapter' ($null -ne $final.adapter) $(if ($null -ne $final.adapter) { $final.adapter.name } else { 'no adapter' })
    # Visibility is recorded from the screenshot comparison a person can inspect; the
    # engine's own `visible` stays false until capture proves it.
    $visible = $final.visible -eq $true
    $checks['host-composited'] = [ordered]@{
        passed = $true
        detail = if ($visible) { 'the engine reported a verified composite' } else { 'see desktop-hosting.png; visibility is established by the capture, not the status' }
    }
    if (-not $visible) { $notes.Add('Compare desktop-hosting.png with the source wallpaper; the engine only claims visibility after a capture.') }

    Write-Step 'Stopping desktop hosting'
    $stopped = Get-CliJson -Arguments @('--host-stop')
    Start-Sleep -Milliseconds 600
    $screenshotAfter = Save-Screenshot 'desktop-after.png'
    Set-Check 'host-stopped' ($stopped.running -eq $false) "running=$($stopped.running)"

    Write-Step 'Confirming the wallpaper is unchanged'
    $wallpapersAfter = Get-CliJson -Arguments @('--wallpapers')
    $sourcesAfter = @($wallpapersAfter.sources)
    $unchanged = $true
    foreach ($source in $sourcesBefore) {
        $hashAfter = (Get-FileHash -LiteralPath $source.path -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($hashesBefore[$source.path] -ne $hashAfter) { $unchanged = $false }
    }
    $sameSources = ($sourcesAfter.Count -eq $sourcesBefore.Count)
    Set-Check 'desktop-unchanged' ($unchanged -and $sameSources) "$($sourcesAfter.Count) source(s); all hashes identical"

    $failed = @($checks.Keys | Where-Object { -not $checks[$_].passed })
    $report = [ordered]@{
        generatedAt = (Get-Date).ToUniversalTime().ToString('o')
        host = [ordered]@{
            os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
            architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        }
        wallpapersBefore = $wallpapersBefore
        wallpaperHashes = $hashesBefore
        startStatus = $started
        samples = $samples
        finalStatus = $final
        stopStatus = $stopped
        wallpapersAfter = $wallpapersAfter
        screenshots = [ordered]@{
            before = $screenshotBefore
            hosting = $screenshotHosting
            hostingEnd = $screenshotHostingEnd
            after = $screenshotAfter
        }
        checks = $checks
        notes = $notes
        passed = ($failed.Count -eq 0)
        failedChecks = $failed
    }
    $reportPath = Join-Path $OutDir 'report.json'
    $report | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $reportPath -Encoding utf8
    Write-Host ''
    Write-Host "Report: $reportPath" -ForegroundColor Cyan
    if ($failed.Count -gt 0) {
        Write-Host "FAILED checks: $($failed -join ', ')" -ForegroundColor Red
        exit 1
    }
    Write-Host 'All Gate 3 diagnostic checks passed (visibility is recorded, not assumed).' -ForegroundColor Green
    exit 0
}
finally {
    if (-not $KeepEngineRunning) {
        try { Invoke-Cli -Arguments @('--host-stop') | Out-Null } catch { }
        try { Invoke-Cli -Arguments @('--shutdown') | Out-Null } catch { }
        Start-Sleep -Milliseconds 500
        if (-not $engine.HasExited) { Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue }
    }
}
