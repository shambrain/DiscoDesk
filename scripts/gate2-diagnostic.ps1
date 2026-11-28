# Gate 2 real-machine diagnostic.
#
# Discovers the wallpaper Windows is actually showing, has the engine analyse it,
# renders preview frames through the engine's real GPU renderer, and records a
# structured report outside the Git repository.
#
# It never changes the desktop background: the only wallpaper API used by the
# engine is read-only, and this script re-reads the desktop before and after to
# prove it did not change.
#
#   pwsh -File scripts/gate2-diagnostic.ps1
#   pwsh -File scripts/gate2-diagnostic.ps1 -OutDir D:\diag -Frames 10
#
# Exit codes: 0 all checks passed, 1 a check failed, 2 setup failed.

[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $env:TEMP 'discodesk-gate2-diagnostic'),
    [int]$Frames = 6,
    [ValidateSet('debug', 'release')]
    [string]$Configuration = 'release',
    [switch]$KeepEngineRunning
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$engineExe = Join-Path $repoRoot "target\$Configuration\discodesk-engine.exe"
$cliExe = Join-Path $repoRoot "target\$Configuration\discodesk-telemetry.exe"

function Write-Step([string]$text) {
    Write-Host "== $text" -ForegroundColor Cyan
}

function Invoke-Cli {
    param([string[]]$Arguments)
    $output = & $cliExe @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "discodesk-telemetry $($Arguments -join ' ') failed: $output"
    }
    return ($output | Out-String)
}

function Get-CliJson {
    param([string[]]$Arguments)
    $text = Invoke-Cli -Arguments ($Arguments + @('--json'))
    return $text | ConvertFrom-Json
}

# --- prerequisites -----------------------------------------------------------

foreach ($exe in @($engineExe, $cliExe)) {
    if (-not (Test-Path -LiteralPath $exe)) {
        Write-Error "Missing $exe. Build it first: cargo build --$Configuration -p discodesk-engine -p discodesk-telemetry"
        exit 2
    }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$previewDir = Join-Path $OutDir 'preview'
if (Test-Path -LiteralPath $previewDir) {
    Remove-Item -LiteralPath $previewDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $previewDir | Out-Null

$checks = [ordered]@{}
$notes = New-Object System.Collections.Generic.List[string]

function Set-Check([string]$name, [bool]$passed, [string]$detail) {
    $checks[$name] = [ordered]@{ passed = $passed; detail = $detail }
    $colour = if ($passed) { 'Green' } else { 'Red' }
    Write-Host ("   {0} {1}: {2}" -f $(if ($passed) { 'ok  ' } else { 'FAIL' }), $name, $detail) -ForegroundColor $colour
}

# --- start the engine --------------------------------------------------------

Write-Step 'Starting the engine'
$logPath = Join-Path $OutDir 'engine.log'
$errPath = Join-Path $OutDir 'engine.err.log'
$engine = Start-Process -FilePath $engineExe `
    -RedirectStandardOutput $logPath `
    -RedirectStandardError $errPath `
    -PassThru -WindowStyle Hidden

$ready = $false
for ($i = 0; $i -lt 150; $i++) {
    Start-Sleep -Milliseconds 200
    if ($engine.HasExited) { break }
    $text = Get-Content -LiteralPath $logPath -Raw -ErrorAction SilentlyContinue
    if ($text -match 'engine ready') { $ready = $true; break }
}
if (-not $ready) {
    Write-Error "The engine did not become ready. See $errPath"
    if (-not $engine.HasExited) { Stop-Process -Id $engine.Id -Force }
    exit 2
}
Write-Host "   engine pid $($engine.Id)"

try {
    # --- discovery -----------------------------------------------------------
    Write-Step 'Discovering the desktop wallpaper'
    Start-Sleep -Milliseconds 800
    $wallpapers = Get-CliJson -Arguments @('--wallpapers')
    $sources = @($wallpapers.sources)
    $attached = @($wallpapers.monitors | Where-Object { $_.attached })
    Set-Check 'discovery' ($sources.Count -gt 0) "$($sources.Count) distinct source(s), $($attached.Count) attached display(s)"

    if ($sources.Count -eq 0) {
        Set-Check 'analysis' $false 'nothing to analyse (solid colour desktop)'
        throw 'no wallpaper to analyse'
    }

    $selected = $wallpapers.selected
    $sourcePath = if ($selected) { $selected.path } else { $sources[0].path }
    $sourceHashBefore = (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash.ToLowerInvariant()

    # --- analysis ------------------------------------------------------------
    Write-Step 'Reading the analysis result'
    $analysis = $null
    for ($i = 0; $i -lt 100; $i++) {
        $analysis = Get-CliJson -Arguments @('--analysis')
        if ($analysis.state -ne 'analyzing') { break }
        Start-Sleep -Milliseconds 250
    }
    Set-Check 'analysis' ($analysis.state -eq 'ready') "state=$($analysis.state) cache=$($analysis.cache)"
    if ($analysis.error) { $notes.Add("analysis error: $($analysis.error)") }

    $meta = $analysis.analysis
    $dimensions = if ($meta) { "$($meta.source.width)x$($meta.source.height)" } else { 'unknown' }
    $fileSize = (Get-Item -LiteralPath $sourcePath).Length
    Set-Check 'image' ($meta -ne $null -and $meta.source.sha256.Length -eq 64) "$dimensions $($meta.source.format) ${fileSize} bytes sha256=$($meta.source.sha256)"
    Set-Check 'detected-hash' ($meta -and $meta.source.sha256 -eq $sourceHashBefore) 'the analysed bytes match the file on disk'

    # --- cache reuse ---------------------------------------------------------
    Write-Step 'Repeating the load to prove cache reuse'
    $restart = $false
    if ($analysis.cache -ne 'hit') {
        # A hit needs a second load of the same content. Restarting the engine is
        # the least invasive way to force one without inventing a command.
        Write-Host '   first load was a miss; restarting the engine to load again'
        Invoke-Cli -Arguments @('--shutdown') | Out-Null
        Start-Sleep -Seconds 2
        $engine = Start-Process -FilePath $engineExe `
            -RedirectStandardOutput $logPath `
            -RedirectStandardError $errPath `
            -PassThru -WindowStyle Hidden
        for ($i = 0; $i -lt 150; $i++) {
            Start-Sleep -Milliseconds 200
            if ($engine.HasExited) { break }
            if ((Get-Content -LiteralPath $logPath -Raw -ErrorAction SilentlyContinue) -match 'engine ready') { break }
        }
        Start-Sleep -Milliseconds 1200
        $restart = $true
        $second = Get-CliJson -Arguments @('--analysis')
        Set-Check 'cache-hit' ($second.cache -eq 'hit') "second load reported cache=$($second.cache) loadMs=$($second.loadMs)"
    }
    else {
        Set-Check 'cache-hit' $true "the first load already reported cache=$($analysis.cache)"
    }

    # --- preview frames ------------------------------------------------------
    Write-Step "Requesting $Frames preview frame(s) from the engine renderer"
    $previewText = & $cliExe --preview-dir $previewDir --frames "$Frames" --json 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) {
        throw "discodesk-telemetry --preview-dir failed: $previewText"
    }
    $preview = $previewText | ConvertFrom-Json
    $frameRows = @($preview.frames)
    Set-Check 'preview-frames' ($frameRows.Count -eq $Frames) "$($frameRows.Count) frame(s) written to $previewDir"

    Add-Type -AssemblyName System.Drawing
    $decoded = 0
    foreach ($frame in $frameRows) {
        try {
            $image = [System.Drawing.Image]::FromFile($frame.file)
            if ($image.Width -gt 0 -and $image.Height -gt 0) { $decoded++ }
            $image.Dispose()
        }
        catch {
            $notes.Add("frame $($frame.file) did not decode: $($_.Exception.Message)")
        }
    }
    Set-Check 'preview-decodable' ($decoded -eq $frameRows.Count) "$decoded/$($frameRows.Count) JPEG frames decode"
    $distinct = @($frameRows | ForEach-Object { $_.frameIndex } | Select-Object -Unique).Count
    Set-Check 'preview-live' ($distinct -gt 1 -or $Frames -eq 1) "$distinct distinct frame index value(s) across $Frames requests"

    # --- renderer telemetry --------------------------------------------------
    Write-Step 'Reading renderer telemetry'
    $render = Get-CliJson -Arguments @('--render')
    $adapterName = if ($render.adapter) { $render.adapter.name } else { $null }
    Set-Check 'gpu-adapter' ($adapterName -ne $null) "$adapterName / $($render.adapter.backend) / $($render.adapter.deviceType) softwareFallback=$($render.adapter.softwareFallback)"
    Set-Check 'gpu-frames' ([int]$render.frames -gt 0) "frames=$($render.frames) p50=$($render.frameTiming.p50Micros)us p95=$($render.frameTiming.p95Micros)us"
    if ($render.error) { $notes.Add("render error: $($render.error)") }

    # --- desktop unchanged ---------------------------------------------------
    Write-Step 'Confirming the desktop wallpaper was not changed'
    $after = Get-CliJson -Arguments @('--wallpapers')
    $afterSource = if ($after.selected) { $after.selected.path } else { @($after.sources)[0].path }
    $sourceHashAfter = (Get-FileHash -LiteralPath $afterSource -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Check 'desktop-unchanged' ($afterSource -eq $sourcePath -and $sourceHashAfter -eq $sourceHashBefore) 'the selected file and its hash are identical'

    # --- report --------------------------------------------------------------
    $failed = @($checks.Keys | Where-Object { -not $checks[$_].passed })
    $report = [ordered]@{
        generatedAt = (Get-Date).ToUniversalTime().ToString('o')
        host = [ordered]@{
            os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
            architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        }
        wallpapers = $wallpapers
        selectedSource = [ordered]@{
            path = $sourcePath
            sha256 = $sourceHashBefore
            bytes = $fileSize
        }
        analysis = $analysis
        render = $render
        preview = $preview
        checks = $checks
        notes = $notes
        passed = ($failed.Count -eq 0)
        failedChecks = $failed
    }

    $reportPath = Join-Path $OutDir 'report.json'
    $report | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $reportPath -Encoding utf8
    Write-Host ''
    Write-Host "Report: $reportPath" -ForegroundColor Cyan
    Write-Host "Preview: $previewDir" -ForegroundColor Cyan

    if ($failed.Count -gt 0) {
        Write-Host "FAILED checks: $($failed -join ', ')" -ForegroundColor Red
        exit 1
    }
    Write-Host 'All Gate 2 diagnostic checks passed.' -ForegroundColor Green
    exit 0
}
finally {
    if (-not $KeepEngineRunning -and $engine -and -not $engine.HasExited) {
        try { Invoke-Cli -Arguments @('--shutdown') | Out-Null } catch { }
        Start-Sleep -Milliseconds 500
        if (-not $engine.HasExited) { Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue }
    }
}
