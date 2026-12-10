# hdc device helpers shared by scripts/device/*.ps1.
# Dot-source after evidence.ps1:  . "$PSScriptRoot\..\..\common\evidence.ps1"
#                                 . "$PSScriptRoot\..\..\common\device.ps1"
#
# Notes baked in from project history (docs/, AGENTS.md):
#   - hilog domain whitelist silently drops logs: always pass -Q domainverifyoff.
#   - hilog buffer rotates fast: stream to file, never rely on post-hoc `hilog -x`.
#   - The x86_64 emulator renders this app pure black: refuse UI assertions on it.
#   - Device clock drifts ~1.8s from host: record both clocks in evidence meta.
#   - uinput modifier state does not persist across `-K` calls: combos must be a
#     single call (docs/P1-Progress.md).
#   - Never exec self-downloaded ELF binaries on device (SELinux W^X).

$script:BUNDLE_NAME = "com.example.myapplication"
$script:ABILITY_NAME = "EntryAbility"
$script:HILOG_TAG = "winc.p1"

# Locates hdc.exe: explicit param > PATH > DevEco Studio default toolchains path.
function Find-Hdc {
    param([string]$HdcPath)
    if ($HdcPath -and (Test-Path -LiteralPath $HdcPath)) { return (Resolve-Path $HdcPath).Path }
    $cmd = Get-Command hdc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        "D:\DevEco Studio\sdk\default\openharmony\toolchains\hdc.exe",
        "C:\Program Files\Huawei\DevEco Studio\sdk\default\openharmony\toolchains\hdc.exe"
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) { return (Resolve-Path $c).Path }
    }
    throw "hdc.exe not found. Pass -HdcPath or add DevEco toolchains to PATH."
}

# Connects (optionally via `hdc tconn <ip>:<port>`) and selects exactly one device.
# Returns the serial string. Throws on no/multiple devices without explicit serial.
function Connect-Device {
    param(
        [string]$Target,          # e.g. 192.168.x.x:5555 (wireless debugging port, per-session)
        [string]$Serial,          # explicit serial when several devices are connected
        [string]$HdcPath
    )
    $script:Hdc = Find-Hdc -HdcPath $HdcPath
    if ($Target) {
        & $script:Hdc tconn $Target 2>&1 | ForEach-Object { Write-StatusLine info "tconn: $_" }
    }
    $targets = @(& $script:Hdc list targets 2>$null | Where-Object { $_ -and $_.Trim() -ne "" -and $_ -notmatch "^\[Empty\]" })
    if ($targets.Count -eq 0) { throw "No device connected (hdc list targets is empty)." }
    if ($Serial) {
        $match = $targets | Where-Object { $_ -eq $Serial -or $_.StartsWith($Serial) }
        if (-not $match) { throw "Serial '$Serial' not in target list: $($targets -join ', ')" }
        $script:DeviceSerial = $match
    } elseif ($targets.Count -eq 1) {
        $script:DeviceSerial = $targets[0]
    } else {
        throw "Multiple devices connected ($($targets -join ', ')). Pass -Serial."
    }
    Write-StatusLine info "device: $($script:DeviceSerial)"
    return $script:DeviceSerial
}

# Runs `hdc shell <command>` on the connected device, returns stdout as string array.
function Invoke-DeviceShell {
    param(
        [Parameter(Mandatory = $true)][string]$Command,
        [int]$TimeoutSec = 30
    )
    $args = @()
    if ($script:DeviceSerial) { $args += @("-t", $script:DeviceSerial) }
    $args += @("shell", $Command)
    $output = & $script:Hdc @args 2>&1
    return @($output | ForEach-Object { "$_" })
}

# Refuses emulator: the x86_64 emulator renders this app pure black (AGENTS.md).
function Assert-RealDevice {
    $abilist = (Invoke-DeviceShell "param get const.product.cpu.abilist" | Select-Object -Last 1)
    $model = (Invoke-DeviceShell "param get const.product.model" | Select-Object -Last 1)
    if ("$abilist" -match "x86_64" -or "$model" -match "emulator") {
        throw "Emulator/x86_64 target detected (abilist=$abilist model=$model). The x86_64 emulator renders this app pure black; run on the arm64 real device only."
    }
    Write-StatusLine info "device ok: model=$model abilist=$abilist"
    return $true
}

# Starts streaming device hilog into a local file. Returns the process object.
# Stop with Stop-HilogCapture.
#   1) `hilog -Q domainverifyoff` is a CONTROL command: it disables the domain
#      whitelist (which silently drops our 0x0057 domain, AGENTS.md) and EXITS -
#      it does not stream.
#   2) `hilog -r` clears the rotating buffer so the stream holds only this run.
#   3) plain `hilog` streams; launched directly via Start-Process with
#      -RedirectStandardOutput (going through `cmd.exe /c "... > file"` breaks:
#      cmd strips the first and last quote of a line that starts with a quote).
function Start-HilogCapture {
    param(
        [Parameter(Mandatory = $true)][string]$OutFile
    )
    $errFile = "$OutFile.err"
    Invoke-DeviceShell "hilog -Q domainverifyoff" | Out-Null
    Invoke-DeviceShell "hilog -r" | Out-Null
    $hdcArgs = @()
    if ($script:DeviceSerial) { $hdcArgs += @("-t", $script:DeviceSerial) }
    $hdcArgs += @("shell", "hilog")
    $proc = Start-Process -FilePath $script:Hdc -ArgumentList $hdcArgs `
        -RedirectStandardOutput $OutFile -RedirectStandardError $errFile `
        -WindowStyle Hidden -PassThru
    Start-Sleep -Milliseconds 800   # let the stream attach
    return $proc
}

function Stop-HilogCapture {
    param([Parameter(Mandatory = $true)]$Process)
    if ($Process -and -not $Process.HasExited) {
        # Kill the cmd -> hdc tree so no orphan keeps writing the file.
        & taskkill /PID $Process.Id /T /F 2>$null | Out-Null
        Start-Sleep -Milliseconds 400
    }
}

# Takes a screenshot on device and pulls it locally. Returns local file path.
function Get-DeviceScreenshot {
    param(
        [Parameter(Mandatory = $true)][string]$LocalPath
    )
    $remote = "/data/local/tmp/winc_test_shot.jpeg"
    Invoke-DeviceShell "snapshot_display -f $remote" | Out-Null
    $args = @("file", "recv", $remote, $LocalPath)
    & $script:Hdc @args 2>&1 | Out-Null
    Invoke-DeviceShell "rm -f $remote" | Out-Null
    if (-not (Test-Path -LiteralPath $LocalPath)) { throw "screenshot recv failed: $LocalPath" }
    return (Resolve-Path $LocalPath).Path
}

# JPEG screenshot analysis: mean luminance + black-pixel fraction.
function Get-ScreenshotStats {
    param([Parameter(Mandatory = $true)][string]$ImagePath)
    Add-Type -AssemblyName System.Drawing
    $bmp = [System.Drawing.Bitmap]::FromFile($ImagePath)
    try {
        $step = [Math]::Max(1, [int]($bmp.Width / 160))
        $samples = 0; $black = 0; $lumSum = [double]0
        for ($y = 0; $y -lt $bmp.Height; $y += $step) {
            for ($x = 0; $x -lt $bmp.Width; $x += $step) {
                $p = $bmp.GetPixel($x, $y)
                $lum = 0.2126 * $p.R + 0.7152 * $p.G + 0.0722 * $p.B
                $lumSum += $lum
                if ($lum -lt 12) { $black++ }
                $samples++
            }
        }
        return [pscustomobject]@{
            width        = $bmp.Width
            height       = $bmp.Height
            samples      = $samples
            meanLuma     = [Math]::Round($lumSum / [Math]::Max(1, $samples), 2)
            blackFrac    = [Math]::Round($black / [Math]::Max(1, $samples), 4)
        }
    } finally {
        $bmp.Dispose()
    }
}

# Injects a key press (single uinput -K call; keycode = OHOS @ohos.multimodalInput.keyCode).
function Send-DeviceKey {
    param([Parameter(Mandatory = $true)][int]$KeyCode)
    Invoke-DeviceShell "uinput -K -d $KeyCode -u $KeyCode" | Out-Null
}

# Injects a modifier combo in ONE uinput call (required: state does not persist across calls).
function Send-DeviceKeyCombo {
    param([Parameter(Mandatory = $true)][int[]]$KeyCodes)
    $down = ($KeyCodes | ForEach-Object { "-d $_" }) -join " "
    $up = ($KeyCodes | ForEach-Object { "-u $_" }) -join " "
    Invoke-DeviceShell "uinput -K $down $up" | Out-Null
}

# Injects a touch click.
function Send-DeviceTouch {
    param(
        [Parameter(Mandatory = $true)][int]$X,
        [Parameter(Mandatory = $true)][int]$Y
    )
    Invoke-DeviceShell "uinput -T -c $X $Y" | Out-Null
}

# Injects a touch drag (native event rate, forces redraw; smoothTime <= 15000ms).
function Send-DeviceDrag {
    param(
        [Parameter(Mandatory = $true)][int]$X1,
        [Parameter(Mandatory = $true)][int]$Y1,
        [Parameter(Mandatory = $true)][int]$X2,
        [Parameter(Mandatory = $true)][int]$Y2,
        [int]$SmoothMs = 3000
    )
    Invoke-DeviceShell "uinput -T -m $X1 $Y1 $X2 $Y2 $SmoothMs" | Out-Null
}

# Launches / force-stops the app under test.
function Start-TestApp {
    Invoke-DeviceShell "aa start -a $script:ABILITY_NAME -b $script:BUNDLE_NAME" | Out-Null
}
function Stop-TestApp {
    Invoke-DeviceShell "aa force-stop $script:BUNDLE_NAME" | Out-Null
}

# Snapshot of faultlogger entries (crash/freeze evidence source).
function Get-FaultlogSnapshot {
    $a = Invoke-DeviceShell "ls /data/log/faultlog/faultlogger/ 2>/dev/null"
    $b = Invoke-DeviceShell "ls /data/log/faultlog/temp/ 2>/dev/null"
    return [pscustomobject]@{
        faultlogger = @($a | Where-Object { $_ -and $_.Trim() -ne "" -and $_ -notmatch "No such file" })
        temp        = @($b | Where-Object { $_ -and $_.Trim() -ne "" -and $_ -notmatch "No such file" })
    }
}

# Compares two snapshots; returns new entries. Empty array = clean run.
function Compare-FaultlogSnapshots {
    param($Before, $After)
    $new = @()
    foreach ($f in $After.faultlogger) { if ($Before.faultlogger -notcontains $f) { $new += "faultlogger/$f" } }
    foreach ($f in $After.temp) { if ($Before.temp -notcontains $f) { $new += "temp/$f" } }
    return $new
}

# Host<->device clock offset (device drifts ~1.8s; AGENTS.md).
function Get-DeviceClockOffset {
    $before = [DateTime]::UtcNow
    $dev = (Invoke-DeviceShell "date +%s.%N" | Select-Object -Last 1)
    $after = [DateTime]::UtcNow
    $devSec = 0.0
    if ("$dev" -match "^(\d+)\.(\d+)") { $devSec = [double]$Matches[1] + [double]("0." + $Matches[2]) }
    $mid = ($before.Ticks + $after.Ticks) / 2 / [TimeSpan]::TicksPerSecond
    return [Math]::Round($devSec - $mid, 3)   # >0: device ahead of host
}

# Convenience: build the meta.json for a device scenario evidence dir.
function Write-DeviceEvidenceMeta {
    param(
        [Parameter(Mandatory = $true)][string]$Dir,
        [Parameter(Mandatory = $true)][string]$Scenario,
        [hashtable]$Extra
    )
    $meta = [ordered]@{
        scenario    = $Scenario
        hostTime    = (Get-Date -Format "o")
        host        = $env:COMPUTERNAME
        device      = $script:DeviceSerial
        clockOffset = Get-DeviceClockOffset
    }
    if ($Extra) { foreach ($k in $Extra.Keys) { $meta[$k] = $Extra[$k] } }
    Write-EvidenceJson -Dir $Dir -FileName "meta.json" -Data $meta
}
