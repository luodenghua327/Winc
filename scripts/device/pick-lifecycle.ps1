# pick-lifecycle.ps1 - pick slot lifecycle: overwrite / dangling / pairing (semi-auto).
#
# Fragile point (plan / winc-app/src/ohos.rs, Index.ets pollPickRequest): the
# pick slot is single-slot. A second request overwrites the first (its proxy
# is dropped, promise never resolves); killing the process with a picker open
# must not block later picks after relaunch.
#
# Scenario A (overwrite, script-driven): two rapid Ctrl+O combos (~400ms
# apart) -> Esc. Expect exactly ONE picker/one pickResult line (slot kept the
# second request, first was overwritten) and no crash.
#
# Scenario B (dangling, human + script): human opens the Save As picker ->
# script force-stops the process (pending promise dies) -> relaunches ->
# human triggers the same command again -> must still work.
#
# Scenario C (pairing): count pickResult/pickFailed lines over the whole run
# and pair them against the triggered requests (single-shot semantics).
#
# Usage: .\pick-lifecycle.ps1 -Target 192.168.x.x:5555
param(
    [string]$Target,
    [string]$Serial,
    [string]$HdcPath,
    [int]$ClickX = 1560,
    [int]$ClickY = 1040,
    [int]$CtrlKey = 2072,
    [int]$OpenKey = 2031,         # KEYCODE_O
    [int]$EscKey = 2070,
    [int]$GapMs = 400,            # gap between the two rapid Ctrl+O
    [switch]$NoLaunch
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "pick-lifecycle"
$ev = New-EvidenceDir $scenario
$fails = 0

function Get-HilogLines {
    if (Test-Path -LiteralPath $hilogFile) { return @(Get-Content -LiteralPath $hilogFile) }
    return @()
}
function Count-Match {
    param([string[]]$Lines, [string]$Pattern)
    return @($Lines | Where-Object { $_ -like "*$Pattern*" }).Count
}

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

# --- Scenario A: rapid double Ctrl+O (overwrite) -------------------------------------
$markA = (Get-HilogLines).Count
Write-StatusLine info "Scenario A: two rapid Ctrl+O (gap ${GapMs}ms) ..."
Send-DeviceTouch -X $ClickX -Y $ClickY
Start-Sleep -Milliseconds 500
Send-DeviceKeyCombo -KeyCodes @($CtrlKey, $OpenKey)
Start-Sleep -Milliseconds $GapMs
Send-DeviceKeyCombo -KeyCodes @($CtrlKey, $OpenKey)
Start-Sleep -Milliseconds 2000
Send-DeviceKey -KeyCode $EscKey                 # close the (single) picker
Start-Sleep -Milliseconds 1000
$shotA = Join-Path $ev "scenarioA-after-esc.jpeg"
Get-DeviceScreenshot -LocalPath $shotA | Out-Null

$linesA = Get-HilogLines | Select-Object -Skip $markA
$pickResultA = Count-Match -Lines $linesA -Pattern "pickResult path="
$pickFailedA = Count-Match -Lines $linesA -Pattern "pickFailed message="
$completedA = $pickResultA + $pickFailedA
if ($completedA -eq 1) {
    # pinned baseline: second request overwrote the first -> exactly one result
    Add-TestResult -Dir $ev -Name "scenarioA-overwrite-single-result" -Status pass -Detail "exactly 1 pickResult/pickFailed line after double Ctrl+O + Esc (single-slot overwrite baseline)"
    Write-StatusLine pass "Scenario A: exactly one pick result (overwrite baseline)"
} elseif ($completedA -eq 0) {
    $fails++
    Add-TestResult -Dir $ev -Name "scenarioA-overwrite-single-result" -Status fail -Detail "no pickResult/pickFailed line after double Ctrl+O + Esc - picker may still be open (Esc missed?) or slot lost the request"
    Write-StatusLine fail "Scenario A: no pick result line"
} else {
    Add-TestResult -Dir $ev -Name "scenarioA-overwrite-single-result" -Status warn -Detail "$completedA pickResult/pickFailed lines after double Ctrl+O + Esc (expected 1; both requests resolved?)"
    Write-StatusLine warn "Scenario A: $completedA result lines (expected 1)"
}

# --- Scenario B: dangling request across process death --------------------------------
Write-StatusLine info "Scenario B: dangling pick across force-stop/relaunch ..."
Write-Host ""
Write-Host "  1) On the device, trigger Save As in the app (menu or Ctrl+Shift+S)"
Write-Host "     so the system SAVE PICKER DIALOG IS OPEN."
Read-Host  "  2) Press Enter here to force-stop the app (pending pick dies)"

Stop-TestApp
Start-Sleep -Milliseconds 1500
Start-TestApp
Start-Sleep -Seconds 4
$markB = (Get-HilogLines).Count          # only lines after relaunch count
$shotB0 = Join-Path $ev "scenarioB-relaunched.jpeg"
Get-DeviceScreenshot -LocalPath $shotB0 | Out-Null

Write-Host ""
Write-Host "  3) Trigger Save As AGAIN in the relaunched app, then complete or"
Write-Host "     cancel the picker."
Read-Host  "  4) Press Enter here to finish Scenario B"
Start-Sleep -Milliseconds 500

$linesB = Get-HilogLines | Select-Object -Skip $markB
$pickResultB = Count-Match -Lines $linesB -Pattern "pickResult path="
$pickFailedB = Count-Match -Lines $linesB -Pattern "pickFailed message="
$startAppB = Count-Match -Lines $linesB -Pattern "startApp density="
$completedB = $pickResultB + $pickFailedB
if ($startAppB -lt 1) {
    Add-TestResult -Dir $ev -Name "scenarioB-relaunch-detected" -Status warn -Detail "no 'startApp density=' line after relaunch in capture window (launch may predate capture read)"
} else {
    Add-TestResult -Dir $ev -Name "scenarioB-relaunch-detected" -Status pass -Detail "startApp marker found after force-stop"
}
if ($completedB -ge 1) {
    Add-TestResult -Dir $ev -Name "scenarioB-dangling-not-blocking" -Status pass -Detail "$completedB pick result line(s) after relaunch - dangling request did not block later picks"
    Write-StatusLine pass "Scenario B: pick works after relaunch ($completedB result line(s))"
} else {
    $fails++
    Add-TestResult -Dir $ev -Name "scenarioB-dangling-not-blocking" -Status fail -Detail "no pickResult/pickFailed line after relaunch - dangling request may be blocking later picks (or human step skipped)"
    Write-StatusLine fail "Scenario B: no pick result after relaunch"
}

Stop-HilogCapture -Process $hilogProc

# --- Scenario C: pairing stats over the whole run --------------------------------------
$linesAll = Get-HilogLines
$pickStats = [ordered]@{
    pickResultLines  = Count-Match -Lines $linesAll -Pattern "pickResult path="
    pickFailedLines  = Count-Match -Lines $linesAll -Pattern "pickFailed message="
    runPickerFailed  = Count-Match -Lines $linesAll -Pattern "runPicker failed:"
    runPickerCancel  = Count-Match -Lines $linesAll -Pattern "runPicker getHostContext undefined"
    scenarioAWindow  = @{ pickResult = $pickResultA; pickFailed = $pickFailedA }
    scenarioBWindow  = @{ pickResult = $pickResultB; pickFailed = $pickFailedB }
}
Write-EvidenceJson -Dir $ev -FileName "pick-stats.json" -Data $pickStats
Add-TestResult -Dir $ev -Name "scenarioC-pairing-stats" -Status info -Detail ($pickStats | ConvertTo-Json -Compress -Depth 4)
Write-StatusLine info "Scenario C stats: see pick-stats.json"

# --- faultlog ----------------------------------------------------------------------------
$faultAfter = Get-FaultlogSnapshot
$newFaults = @(Compare-FaultlogSnapshots -Before $faultBefore -After $faultAfter)
if ($newFaults.Count -gt 0) {
    $fails++
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status fail -Detail ("new entries: " + ($newFaults -join ", "))
    Write-StatusLine fail "new faultlog entries: $($newFaults -join ', ')"
} else {
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status pass -Detail "faultlogger/temp unchanged across scenarios A/B"
    Write-StatusLine pass "no new faultlog entries"
}

Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{
    gapMs = $GapMs; clickX = $ClickX; clickY = $ClickY
    note = "Scenario B is human-assisted (Save As prompts)"
}
if ($fails -gt 0) {
    Write-StatusLine fail "$scenario : $fails assertion(s) FAILED ($ev)"
    exit 1
}
Write-StatusLine pass "$scenario : all assertions passed ($ev)"
exit 0
