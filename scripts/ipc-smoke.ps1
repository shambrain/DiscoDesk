<#
.SYNOPSIS
    End-to-end smoke test of the DiscoDesk engine IPC contract.

.DESCRIPTION
    Starts the real engine binary, talks to it over the real Windows named pipe,
    and verifies the framing, envelope, command handling and shutdown path from
    the outside. Nothing here mocks the transport.

    This is the Gate 0 integration check that the Studio will later replace with
    its own client. It exists because "the crate compiles" is not evidence that
    the engine process actually serves the protocol.

    Exits 0 only if every assertion passes.

.PARAMETER Configuration
    debug (default) or release-with-symbols.
#>
[CmdletBinding()]
param(
    [ValidateSet('debug', 'release-with-symbols', 'release')]
    [string]$Configuration = 'debug',

    # Skips the Studio/engine boundary check. Intended for debugging the engine
    # alone; the canonical run must include it.
    [switch]$SkipStudio
)

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$exe = Join-Path $repoRoot "target\$Configuration\discodesk-engine.exe"

if (-not (Test-Path -LiteralPath $exe)) {
    Write-Error "Engine binary not found at $exe. Build it first: scripts/vs/Invoke-DiscoDeskVS.ps1 -Action BuildDebug"
    exit 2
}

$magic = [byte[]](0x44, 0x44, 0x46, 0x31)   # "DDF1"
$protocolVersion = 1
$failures = New-Object System.Collections.Generic.List[string]

function Write-Frame {
    param(
        [System.IO.Stream]$Stream,
        [int]$Version,
        [string]$Json
    )
    $payload = [System.Text.Encoding]::UTF8.GetBytes($Json)
    $header = New-Object System.Collections.Generic.List[byte]
    $header.AddRange($script:magic)
    $header.AddRange([BitConverter]::GetBytes([uint16]$Version))
    $header.AddRange([BitConverter]::GetBytes([uint32]$payload.Length))
    $Stream.Write($header.ToArray(), 0, 10)
    if ($payload.Length -gt 0) { $Stream.Write($payload, 0, $payload.Length) }
    $Stream.Flush()
}

function Read-Exact {
    param([System.IO.Stream]$Stream, [int]$Count)
    $buffer = New-Object byte[] $Count
    $offset = 0
    while ($offset -lt $Count) {
        $read = $Stream.Read($buffer, $offset, $Count - $offset)
        if ($read -le 0) { throw "connection closed after $offset of $Count bytes" }
        $offset += $read
    }
    return $buffer
}

function Read-Frame {
    param([System.IO.Stream]$Stream)
    $header = Read-Exact -Stream $Stream -Count 10
    if (-not ($header[0] -eq 0x44 -and $header[1] -eq 0x44 -and $header[2] -eq 0x46 -and $header[3] -eq 0x31)) {
        throw "bad magic in response header"
    }
    $version = [BitConverter]::ToUInt16($header, 4)
    $length = [BitConverter]::ToUInt32($header, 6)
    if ($length -gt 1048576) { throw "response payload of $length bytes exceeds the limit" }
    $payload = if ($length -gt 0) { Read-Exact -Stream $Stream -Count $length } else { @() }
    $json = [System.Text.Encoding]::UTF8.GetString($payload)
    return [pscustomobject]@{ Version = $version; Json = ($json | ConvertFrom-Json) }
}

function Assert-Equal {
    param($Actual, $Expected, [string]$What)
    if ($Actual -ne $Expected) {
        $script:failures.Add("$What : expected '$Expected', got '$Actual'")
        Write-Host "  FAIL $What (expected '$Expected', got '$Actual')" -ForegroundColor Red
    } else {
        Write-Host "  ok   $What = $Actual" -ForegroundColor Green
    }
}

function Assert-True {
    param([bool]$Condition, [string]$What)
    if (-not $Condition) {
        $script:failures.Add("$What : assertion failed")
        Write-Host "  FAIL $What" -ForegroundColor Red
    } else {
        Write-Host "  ok   $What" -ForegroundColor Green
    }
}

Write-Host "Engine: $exe" -ForegroundColor Cyan

# 1. Ask the engine where its endpoint is (its own default derivation).
$endpoint = (& $exe --print-endpoint).Trim()
if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($endpoint)) {
    Write-Error "--print-endpoint failed"
    exit 1
}
Write-Host "Endpoint: $endpoint" -ForegroundColor Cyan

# 2. Verify --version works and does not start the engine.
$versionText = (& $exe --version).Trim()
Assert-Equal -Actual ($versionText -like 'discodesk-engine *') -Expected $true -What '--version prints a name and version'

# 3. Start the real engine process.
#    ProcessStartInfo is used instead of Start-Process -PassThru because the
#    object Start-Process returns does not always expose a reliable ExitCode.
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe
$psi.Arguments = "--endpoint `"$endpoint`" --log-level info"
$psi.RedirectStandardOutput = $true
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true

$proc = [System.Diagnostics.Process]::Start($psi)

try {
    # 4. Wait for the readiness line rather than sleeping blindly.
    $readyLine = $proc.StandardOutput.ReadLine()
    if ($null -eq $readyLine -or $readyLine -notmatch 'engine ready') {
        throw "engine did not report readiness; first line was: $readyLine"
    }
    $null = $proc.StandardOutput.ReadLine()   # protocol/state line
    Write-Host "  ok   engine reported readiness ($readyLine)" -ForegroundColor Green

    # 4b. Studio/engine boundary, using the real Studio binary.
    #
    # This runs before the script opens its own pipe because the engine serves
    # one connection at a time: a second client would block until the first
    # disconnects. Running the probe first also proves the engine's accept loop
    # recovers after a client disconnects.
    if (-not $SkipStudio) {
        $studio = Join-Path $repoRoot "target\$Configuration\discodesk-studio.exe"
        if (-not (Test-Path -LiteralPath $studio)) {
            $failures.Add("the Studio binary is missing at $studio; build it with 'npx tauri build' or include the studio crate in the workspace build")
            Write-Host "  FAIL Studio binary missing: $studio" -ForegroundColor Red
        } else {
            $probeOutput = & $studio --probe --endpoint $endpoint 2>&1
            $probeExit = $LASTEXITCODE
            $probeText = ($probeOutput | Out-String)
            Assert-Equal -Actual $probeExit -Expected 0 -What 'Studio --probe exit code'

            $probe = $null
            try { $probe = $probeText | ConvertFrom-Json } catch { }
            if ($null -eq $probe) {
                $failures.Add("Studio --probe did not print JSON: $probeText")
                Write-Host "  FAIL Studio --probe output was not JSON" -ForegroundColor Red
            } else {
                Assert-Equal -Actual $probe.kind -Expected 'connected' -What 'Studio reports the engine as connected'
                # The engine owns audio capture from start-up (Gate 1), so the idle state is
    # Listening rather than IdleReady.
    $stateOk = $probe.status.state -in @('Listening', 'AudioActive', 'IdleReady')
    Assert-True -Condition $stateOk -What "Studio reads the engine state ($($probe.status.state))"
                Assert-Equal -Actual $probe.status.protocolVersion -Expected 1 -What 'Studio and engine agree on the protocol'
            }
        }
    }

    # 4c. Telemetry CLI against the same engine.
    #
    # Runs before this script opens its pipe, because the engine serves one
    # connection at a time. It proves the CLI speaks the real protocol rather
    # than opening WASAPI itself.
    $telemetry = Join-Path $repoRoot "target\$Configuration\discodesk-telemetry.exe"
    if (-not (Test-Path -LiteralPath $telemetry)) {
        $failures.Add("the telemetry CLI is missing at $telemetry")
        Write-Host "  FAIL telemetry CLI missing: $telemetry" -ForegroundColor Red
    } else {
        $telemetryOutput = & $telemetry --json --count 1 --interval 100 --endpoint $endpoint 2>&1
        Assert-Equal -Actual $LASTEXITCODE -Expected 0 -What 'telemetry CLI exit code'
        $telemetryJson = $null
        try { $telemetryJson = ($telemetryOutput | Out-String) | ConvertFrom-Json } catch { }
        if ($null -eq $telemetryJson) {
            $failures.Add('the telemetry CLI did not print JSON')
            Write-Host '  FAIL telemetry CLI output was not JSON' -ForegroundColor Red
        } else {
            Assert-True -Condition ($null -ne $telemetryJson.audio) -What 'telemetry CLI reported an audio object'
            Assert-True -Condition ($null -ne $telemetryJson.engineState) -What 'telemetry CLI reported the engine state'
            Assert-True -Condition ($null -ne $telemetryJson.audio.stats) -What 'telemetry CLI reported capture counters'
        }
    }

    # 5. Connect over the real named pipe.
    #    NamedPipeClientStream takes the pipe NAME, not the full `\\.\pipe\...`
    #    path that --print-endpoint reports, so strip the fixed prefix.
    $pipePrefix = '\\.\pipe\'
    $pipeName = if ($endpoint.StartsWith($pipePrefix)) { $endpoint.Substring($pipePrefix.Length) } else { $endpoint }
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
    $pipe.Connect(5000)
    Write-Host "  ok   connected to the named pipe" -ForegroundColor Green

    # 6. GetEngineStatus
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":1,"command":"GetEngineStatus"}'
    $response = Read-Frame -Stream $pipe
    Assert-Equal -Actual $response.Version -Expected 1 -What 'response frame version'
    Assert-Equal -Actual $response.Json.request_id -Expected 1 -What 'request_id is echoed'
    # Gate 1: the engine owns audio capture from start-up.
    $engineStateOk = $response.Json.result.state -in @('Listening', 'AudioActive', 'IdleReady')
    Assert-True -Condition $engineStateOk -What "engine state ($($response.Json.result.state))"
    Assert-Equal -Actual $response.Json.result.isRunning -Expected $true -What 'isRunning'
    Assert-Equal -Actual $response.Json.result.surfaceCount -Expected 0 -What 'surfaceCount (no desktop host yet)'

    # 7. GetPlatformCapabilities must not overclaim.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":2,"command":"GetPlatformCapabilities"}'
    $caps = Read-Frame -Stream $pipe
    Assert-Equal -Actual $caps.Json.result.probed -Expected $true -What 'capabilities are probed'
    # Gate 2 renders previews but does not host the desktop: that is Gate 3 and must
    # not be claimed as supported.
    Assert-Equal -Actual $caps.Json.result.wallpaperHosting -Expected $true -What 'wallpaper hosting is available on Windows'
    Assert-Equal -Actual $caps.Json.result.systemAudioCapture -Expected $true -What 'system audio capture is supported'
    Assert-Equal -Actual $caps.Json.result.perAppAudioCapture -Expected 'unknown' -What 'per-app capture stays unknown, not unsupported'

    # 8. A deferred command must refuse with NotImplemented (1015) and keep the
    #    connection open, so the next request still works.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":3,"command":"GetAudioSources"}'
    $deferred = Read-Frame -Stream $pipe
    Assert-Equal -Actual $deferred.Json.error.code -Expected 1015 -What 'GetAudioSources is NotImplemented'
    # GetAudioSources is per-application capture, which is Gate 6, not Gate 1.
    Assert-Equal -Actual ($deferred.Json.error.message -match 'Gate 6') -Expected $true -What 'the refusal names its gate'

    # 8b. Gate 1 audio commands are implemented and answer coherently.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":20,"command":"GetAudioTelemetry"}'
    $audioTelemetry = Read-Frame -Stream $pipe
    Assert-Equal -Actual $audioTelemetry.Json.request_id -Expected 20 -What 'audio telemetry is correlated'
    Assert-True -Condition ($null -ne $audioTelemetry.Json.result.audio) -What 'audio telemetry carries an audio object'
    Assert-True -Condition ($null -ne $audioTelemetry.Json.result.audio.stats) -What 'audio telemetry carries counters'

    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":21,"command":"StartAudio"}'
    $audioStart = Read-Frame -Stream $pipe
    Assert-True -Condition ($null -eq $audioStart.Json.error) -What 'StartAudio succeeds'

    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":22,"command":"StopAudio"}'
    $audioStop = Read-Frame -Stream $pipe
    Assert-True -Condition ($null -eq $audioStop.Json.error) -What 'StopAudio succeeds'
    Assert-Equal -Actual $audioStop.Json.result.audio.state -Expected 'Stopped' -What 'StopAudio reports Stopped'

    # 8c. Gate 3 desktop host status exists, is idle unless asked, and never claims
    #     visibility when nothing is hosting.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":23,"command":"GetDesktopHostStatus"}'
    $hostStatus = Read-Frame -Stream $pipe
    Assert-True -Condition ($null -eq $hostStatus.Json.error) -What 'GetDesktopHostStatus succeeds'
    Assert-Equal -Actual $hostStatus.Json.result.running -Expected $false -What 'desktop host is not running unless asked'
    Assert-Equal -Actual $hostStatus.Json.result.visible -Expected $false -What 'desktop host does not claim visibility when idle'
    Assert-Equal -Actual $hostStatus.Json.result.hostingAvailable -Expected $true -What 'desktop hosting is reported as available on Windows'

    # 9. An unknown command must be rejected, not defaulted.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":4,"command":"NoSuchCommand"}'
    $unknown = Read-Frame -Stream $pipe
    Assert-Equal -Actual $unknown.Json.error.code -Expected 1006 -What 'unknown command is rejected'

    # 10. ShutdownEngine replies, then the process must exit on its own.
    Write-Frame -Stream $pipe -Version $protocolVersion `
        -Json '{"version":1,"request_id":5,"command":"ShutdownEngine"}'
    $shutdown = Read-Frame -Stream $pipe
    Assert-Equal -Actual $shutdown.Json.request_id -Expected 5 -What 'shutdown is acknowledged'

    $pipe.Dispose()

    if (-not $proc.WaitForExit(10000)) {
        $failures.Add('the engine did not exit within 10s of ShutdownEngine')
        Write-Host '  FAIL engine did not exit after ShutdownEngine' -ForegroundColor Red
    } else {
        # The timed overload does not guarantee the exit code is populated on
        # the object returned by Start-Process; the parameterless WaitForExit
        # plus Refresh does.
        $proc.WaitForExit()
        $proc.Refresh()
        Write-Host "  ok   engine exited with code $($proc.ExitCode)" -ForegroundColor Green
        Assert-Equal -Actual $proc.ExitCode -Expected 0 -What 'engine exit code'
    }
}
finally {
    if (-not $proc.HasExited) {
        Write-Host '  cleaning up: stopping the engine process' -ForegroundColor Yellow
        try { $proc.Kill() } catch { }
        $proc.WaitForExit(5000) | Out-Null
    }
    $proc.Dispose()
}

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "SMOKE TEST FAILED ($($failures.Count) assertion(s))" -ForegroundColor Red
    $failures | ForEach-Object { Write-Host "  - $_" -ForegroundColor Red }
    exit 1
}

Write-Host 'IPC SMOKE TEST PASSED' -ForegroundColor Green
exit 0
