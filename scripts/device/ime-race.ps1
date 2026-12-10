# ime-race.ps1 - IME bridge race regression (semi-auto).
#
# Fragile point (plan / docs/P1-Progress.md): Index.ets attachImeBridge.
# Focus steal (system picker takes focus) can silently revoke the IME client
# (error 12800009); the historical A2 symptom was an attach-failed log flood
# at ~250ms polling cadence.
#
# Loop per cycle: click editor (focus) -> inject a letter -> inject Ctrl+O
# (opens the file picker, focus stolen, IME client revoked) -> Esc to close
# -> click editor again (re-attach) -> inject a letter.
#
# Usage (app must already be installed on the real device):
#   .\ime-race.ps1 -Target 192.168.x.x:5555 -Cycles 10
# Coordinates default to the P1-verified editor center; calibrate once per
# device and pass -ClickX/-ClickY.
#
# Assertions (result.json):
#   no attach-failed flood (<= 3x cycles lines = fail, <= cycles = warn);
#   no 12800009 flood; zero new faultlog entries; before/after screenshots
#   recorded for char-loss inspection.
param(
    [string]$Target,
    [string]$Serial,
    [string]$HdcPath,
    [int]$Cycles = 10,
    [int]$ClickX = 1560,
    [int]$ClickY = 1040,
    [int]$LetterKey = 2017,       # KEYCODE_A
    [int]$ComboKey = 2031,        # KEYCODE_O (Ctrl+O = open file picker)
    [int]$ComboMod = 2072,        # KEYCODE_CTRL_LEFT
    [int]$EscKey = 2070,          # KEYCODE_ESCAPE
    [switch]$NoLaunch             # app already running: skip aa start
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "ime-race"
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

# --- run the race loop ---------------------------------------------------------
for ($i = 1; $i -le $Cycles; $i++) {
    Send-DeviceTouch -X $ClickX -Y $ClickY
    Start-Sleep -Milliseconds 400
    Send-DeviceKey -KeyCode $LetterKey
    Start-Sleep -Milliseconds 250
    Send-DeviceKeyCombo -KeyCodes @($ComboMod, $ComboKey)   # single call: modifiers do not persist across -K calls
    Start-Sleep -Milliseconds 1500                          # picker opens, focus stolen
    Send-DeviceKey -KeyCode $EscKey
    Start-Sleep -Milliseconds 600
    Send-DeviceTouch -X $ClickX -Y $ClickY
    Start-Sleep -Milliseconds 400
    Send-DeviceKey -KeyCode $LetterKey
    Start-Sleep -Milliseconds 250
    Write-StatusLine info "cycle $i/$Cycles done"
}

Start-Sleep -Seconds 2
$shotAfter = Join-Path $ev "after.jpeg"
Get-DeviceScreenshot -LocalPath $shotAfter | Out-Null
$statsAfter = Get-ScreenshotStats -ImagePath $shotAfter

Stop-HilogCapture -Process $hilogProc

# --- analyze hilog --------------------------------------------------------------
$attachFailed = 0; $attached = 0; $rebuild = 0; $err12800009 = 0; $insertText = 0
if (Test-Path -LiteralPath $hilogFile) {
    $attachFailed = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME bridge attach failed").Count
    $attached     = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME bridge attached (framework channel)").Count
    $rebuild      = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME bridge rebuild").Count
    $err12800009  = @(Select-String -LiteralPath $hilogFile -SimpleMatch "12800009").Count
    $insertText   = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME insertText").Count
}
$imeStats = [ordered]@{
    cycles = $Cycles
    attachFailed = $attachFailed
    attached = $attached
    rebuild = $rebuild
    err12800009 = $err12800009
    imeInsertText = $insertText
}
Write-EvidenceJson -Dir $ev -FileName "ime-stats.json" -Data $imeStats
Write-StatusLine info ("ime stats: attachFailed={0} attached={1} rebuild={2} 12800009={3} insertText={4}" -f $attachFailed, $attached, $rebuild, $err12800009, $insertText)

# attach-failed flood: the A2 symptom was a ~250ms-cadence flood. A transient
# failure per cycle is tolerated; multiples of the cycle count are not.
$floodLimit = 3 * $Cycles
if ($attachFailed -ge $floodLimit) {
    $fails++
    Add-TestResult -Dir $ev -Name "no-attach-failed-flood" -Status fail -Detail "$attachFailed attach-failed lines over $Cycles cycles (limit $floodLimit) - A2 flood symptom"
    Write-StatusLine fail "attach-failed flood: $attachFailed lines"
} elseif ($attachFailed -gt $Cycles) {
    Add-TestResult -Dir $ev -Name "no-attach-failed-flood" -Status warn -Detail "$attachFailed attach-failed lines over $Cycles cycles (transient, below flood limit)"
    Write-StatusLine warn "attach-failed above cycle count: $attachFailed"
} else {
    Add-TestResult -Dir $ev -Name "no-attach-failed-flood" -Status pass -Detail "$attachFailed attach-failed lines over $Cycles cycles"
    Write-StatusLine pass "no attach-failed flood ($attachFailed lines)"
}

# 12800009 (IME client silently revoked / double attach): count follows the
# attach-failed message body, so only flood-level counts fail here.
if ($err12800009 -ge $floodLimit) {
    $fails++
    Add-TestResult -Dir $ev -Name "no-12800009-flood" -Status fail -Detail "$err12800009 lines mention 12800009 (limit $floodLimit)"
    Write-StatusLine fail "12800009 flood: $err12800009 lines"
} else {
    Add-TestResult -Dir $ev -Name "no-12800009-flood" -Status pass -Detail "$err12800009 lines mention 12800009"
    Write-StatusLine pass "no 12800009 flood ($err12800009 lines)"
}

# --- faultlog ---------------------------------------------------------------------
$faultAfter = Get-FaultlogSnapshot
$newFaults = @(Compare-FaultlogSnapshots -Before $faultBefore -After $faultAfter)
if ($newFaults.Count -gt 0) {
    $fails++
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status fail -Detail ("new entries: " + ($newFaults -join ", "))
    Write-StatusLine fail "new faultlog entries: $($newFaults -join ', ')"
} else {
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status pass -Detail "faultlogger/temp unchanged"
    Write-StatusLine pass "no new faultlog entries"
}

# --- evidence-only: screenshot stats (char-loss needs human inspection) ------------
Add-TestResult -Dir $ev -Name "screenshot-after" -Status info -Detail "after.jpeg meanLuma=$($statsAfter.meanLuma) blackFrac=$($statsAfter.blackFrac) - compare with earlier runs for char-loss inspection"

Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{
    cycles = $Cycles; clickX = $ClickX; clickY = $ClickY; letterKey = $LetterKey
}
if ($fails -gt 0) {
    Write-StatusLine fail "$scenario : $fails assertion(s) FAILED ($ev)"
    exit 1
}
Write-StatusLine pass "$scenario : all assertions passed ($ev)"
exit 0
