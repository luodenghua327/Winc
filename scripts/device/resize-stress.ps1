# resize-stress.ps1 - present-vs-surface-destroy stress (automated).
#
# Fragile point (plan / xcomp.cpp): the UI thread can be dragged into a 3s
# RequestBuffer IPC while the surface is being destroyed -> ANR; the 12-06
# crash and 12-10 freeze share this root cause. This script churns the
# surface (window edge resize drags in free-window mode) while keeping a
# redraw load (editor drags at native event rate).
#
# Usage: .\resize-stress.ps1 -Target 192.168.x.x:5555 -Cycles 20
# Edge coordinates default to the right window border on the MateBook Pro
# (screen ~3120x2080, app window maximized). CALIBRATE ONCE per device: the
# edge point must sit on the window resize border; pass -EdgeX1/-EdgeY1.
#
# Assertions (result.json):
#   zero new faultlog entries (AppFreeze/ANR/CppCrash = the C-a 3s-block risk);
#   present-failure counters recorded for trend comparison (warn when > 0).
param(
    [string]$Target,
    [string]$Serial,
    [string]$HdcPath,
    [int]$Cycles = 20,
    # window right-edge resize drag (shrink ~200px then the next cycle re-expands via reversed drag)
    [int]$EdgeX1 = 3116,
    [int]$EdgeY1 = 1040,
    [int]$EdgeX2 = 2916,
    [int]$EdgeY2 = 1040,
    # redraw-load drag inside the editor (P1-verified pattern, native event rate)
    [int]$LoadX1 = 1500,
    [int]$LoadY1 = 800,
    [int]$LoadX2 = 2300,
    [int]$LoadY2 = 1300,
    [int]$LoadMs = 2000,
    [switch]$NoLaunch
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "resize-stress"
$ev = New-EvidenceDir $scenario
$fails = 0

Connect-Device -Target $Target -Serial $Serial -HdcPath $HdcPath | Out-Null
Assert-RealDevice | Out-Null

$faultBefore = Get-FaultlogSnapshot
$hilogFile = Join-Path $ev "hilog.txt"
$hilogProc = Start-HilogCapture -OutFile $hilogFile

if (-not $NoLaunch) {
    Stop-TestApp                      # clean launch: aa start on a running app is a log-less no-op
    Start-Sleep -Milliseconds 800
    Start-TestApp
    Start-Sleep -Seconds 4
}

# --- stress loop -------------------------------------------------------------------
for ($i = 1; $i -le $Cycles; $i++) {
    # resize attempt: drag the window edge (alternate direction each cycle so
    # the window oscillates instead of shrinking to minimum)
    $x1 = $EdgeX1; $x2 = $EdgeX2
    if ($i % 2 -eq 0) { $x1 = $EdgeX2; $x2 = $EdgeX1 }
    Send-DeviceDrag -X1 $x1 -Y1 $EdgeY1 -X2 $x2 -Y2 $EdgeY2 -SmoothMs 1200
    Start-Sleep -Milliseconds 800
    # redraw load: editor drag at native event rate
    Send-DeviceDrag -X1 $LoadX1 -Y1 $LoadY1 -X2 $LoadX2 -Y2 $LoadY2 -SmoothMs $LoadMs
    Start-Sleep -Milliseconds 300
    if (($i % 5) -eq 0) {
        $shot = Join-Path $ev "cycle$i.jpeg"
        Get-DeviceScreenshot -LocalPath $shot | Out-Null
        Write-StatusLine info "cycle $i/$Cycles (screenshot taken)"
    } else {
        Write-StatusLine info "cycle $i/$Cycles"
    }
}

Start-Sleep -Seconds 2
Stop-HilogCapture -Process $hilogProc

# --- analyze hilog -------------------------------------------------------------------
$presentFail = 0; $cacheFull = 0; $fromNativeFail = 0; $surfaceDestroyed = 0
$surfaceChanged = 0; $foreground = 0; $background = 0
$presentedSamples = @()
if (Test-Path -LiteralPath $hilogFile) {
    $presentFail      = @(Select-String -LiteralPath $hilogFile -SimpleMatch "present fail at").Count
    $cacheFull        = @(Select-String -LiteralPath $hilogFile -SimpleMatch "mapped cache full").Count
    $fromNativeFail   = @(Select-String -LiteralPath $hilogFile -SimpleMatch "FromNativeWindowBuffer failed").Count
    $surfaceDestroyed = @(Select-String -LiteralPath $hilogFile -SimpleMatch "surface destroyed").Count
    $surfaceChanged   = @(Select-String -LiteralPath $hilogFile -SimpleMatch "surface changed").Count
    $foreground       = @(Select-String -LiteralPath $hilogFile -SimpleMatch "app foreground").Count
    $background       = @(Select-String -LiteralPath $hilogFile -SimpleMatch "app background").Count
    # v11 slot format: "presented slot=0 240 frames (fail=0)" — optional "slot=N " keeps
    # the regex compatible with the pre-v10.x format "presented 240 frames (fail=0)".
    foreach ($m in (Select-String -LiteralPath $hilogFile -Pattern 'presented (?:slot=\d+ )?(\d+) frames \(fail=(\d+)\)')) {
        $presentedSamples += [pscustomobject]@{
            frames = [int]$m.Matches[0].Groups[1].Value
            fail   = [int]$m.Matches[0].Groups[2].Value
            line   = $m.LineNumber
        }
    }
}

$presentStats = [ordered]@{
    cycles = $Cycles
    presentFail = $presentFail
    mappedCacheFull = $cacheFull
    fromNativeWindowBufferFailed = $fromNativeFail
    surfaceDestroyed = $surfaceDestroyed
    surfaceChanged = $surfaceChanged
    appForeground = $foreground
    appBackground = $background
    presentedCounters = $presentedSamples
}
Write-EvidenceJson -Dir $ev -FileName "present-stats.json" -Data $presentStats
Write-StatusLine info ("present stats: failAt={0} cacheFull={1} fromNativeFail={2} surfaceDestroyed={3} surfaceChanged={4} presentedMarkers={5}" -f $presentFail, $cacheFull, $fromNativeFail, $surfaceDestroyed, $surfaceChanged, $presentedSamples.Count)

# surface churn evidence: at least the load drags must have produced frames
if ($presentedSamples.Count -eq 0) {
    $fails++
    Add-TestResult -Dir $ev -Name "render-activity" -Status fail -Detail "no 'presented N frames' marker in hilog - app not rendering (wrong coords? crash?)"
    Write-StatusLine fail "no render activity captured"
} else {
    Add-TestResult -Dir $ev -Name "render-activity" -Status pass -Detail "$($presentedSamples.Count) 'presented N frames' marker(s)"
    Write-StatusLine pass "render activity present ($($presentedSamples.Count) markers)"
}

if ($presentFail -gt 0) {
    Add-TestResult -Dir $ev -Name "present-failures" -Status warn -Detail "$presentFail 'present fail at' line(s) recorded (trend baseline; not a freeze by itself)"
    Write-StatusLine warn "$presentFail present-failure line(s)"
} else {
    Add-TestResult -Dir $ev -Name "present-failures" -Status pass -Detail "zero 'present fail at' lines"
    Write-StatusLine pass "zero present failures"
}

# --- faultlog: the core no-freeze assertion -------------------------------------------
$faultAfter = Get-FaultlogSnapshot
$newFaults = @(Compare-FaultlogSnapshots -Before $faultBefore -After $faultAfter)
if ($newFaults.Count -gt 0) {
    $fails++
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status fail -Detail ("new entries: " + ($newFaults -join ", "))
    Write-StatusLine fail "new faultlog entries: $($newFaults -join ', ')"
} else {
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status pass -Detail "no AppFreeze/ANR/crash faultlog during $Cycles resize+load cycles"
    Write-StatusLine pass "no new faultlog entries (no freeze)"
}

Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{
    cycles = $Cycles
    edge = "$EdgeX1,$EdgeY1 -> $EdgeX2,$EdgeY2"
    load = "$LoadX1,$LoadY1 -> $LoadX2,$LoadY2 ${LoadMs}ms"
    note = "edge coords must be calibrated once per device (window resize border)"
}
if ($fails -gt 0) {
    Write-StatusLine fail "$scenario : $fails assertion(s) FAILED ($ev)"
    exit 1
}
Write-StatusLine pass "$scenario : all assertions passed ($ev)"
exit 0
