# truncation.ps1 - silent-truncation evidence capture (semi-auto, human pastes).
#
# Fragile point (plan / napi_init.cpp): four `char[4096]` buffers on the NAPI
# boundary; IME large-paste gets truncated, and CJK truncation lands in the
# middle of a UTF-8 sequence -> the Rust side drops the whole segment.
# This is an EVIDENCE-ONLY scenario (B1/D3 known defect): it quantifies the
# current behavior to pin a baseline for a later fix. No pass/fail on the
# truncation itself.
#
# Usage:
#   .\truncation.ps1 -Target 192.168.x.x:5555
#   Then follow the printed instructions: paste >4KB of text (with a CJK
#   section) into the editor THROUGH THE IME PATH (soft input panel / IME
#   clipboard). A plain hardware Ctrl+V goes through winc's internal
#   clipboard and BYPASSES the IME bridge - it will not exercise the
#   imeCommit/char[4096] path under test.
param(
    [string]$Target,
    [string]$Serial,
    [string]$HdcPath,
    [int]$ClickX = 1560,
    [int]$ClickY = 1040,
    [int]$MinExpectedBytes = 4096,      # human should paste at least this much
    [switch]$NoLaunch
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "truncation"
$ev = New-EvidenceDir $scenario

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

Send-DeviceTouch -X $ClickX -Y $ClickY      # focus the editor
Start-Sleep -Milliseconds 500
$shotBefore = Join-Path $ev "before-paste.jpeg"
Get-DeviceScreenshot -LocalPath $shotBefore | Out-Null

Write-Host ""
Write-Host "  Paste evidence capture (known-defect baseline, no pass/fail):"
Write-Host "  1) Focus the editor on the device (already clicked at $ClickX,$ClickY)."
Write-Host "  2) Paste >$MinExpectedBytes bytes of text INCLUDING a CJK section,"
Write-Host "     through the IME path (soft input panel / IME clipboard) - NOT hardware Ctrl+V."
Read-Host  "  3) Press Enter here when the paste has landed"
Start-Sleep -Milliseconds 1000

$shotAfter = Join-Path $ev "after-paste.jpeg"
Get-DeviceScreenshot -LocalPath $shotAfter | Out-Null
Read-Host  "  4) (optional: scroll to show the paste tail) Press Enter to finish"

Stop-HilogCapture -Process $hilogProc

# --- analyze the IME commit path -------------------------------------------------------
$imeCommitLens = @(); $insertTextLens = @(); $previewCount = 0; $deleteLeftCount = 0
if (Test-Path -LiteralPath $hilogFile) {
    # napi path: `imeCommit text=[...] len=<n>`
    foreach ($m in (Select-String -LiteralPath $hilogFile -Pattern 'imeCommit text=\[.*\] len=(\d+)')) {
        $imeCommitLens += [int]$m.Matches[0].Groups[1].Value
    }
    # ArkTS bridge: `IME insertText [<text>]`
    foreach ($m in (Select-String -LiteralPath $hilogFile -Pattern 'IME insertText \[(.*)\]')) {
        $insertTextLens += $m.Matches[0].Groups[1].Value.Length
    }
    $previewCount   = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME setPreviewText").Count
    $deleteLeftCount = @(Select-String -LiteralPath $hilogFile -SimpleMatch "IME deleteLeft").Count
}

$statsBefore = Get-ScreenshotStats -ImagePath $shotBefore
$statsAfter = Get-ScreenshotStats -ImagePath $shotAfter

$truncData = [ordered]@{
    imeCommitCount   = $imeCommitLens.Count
    imeCommitLens    = $imeCommitLens
    imeCommitMax     = ($imeCommitLens | Measure-Object -Maximum).Maximum
    imeCommitTotal   = ($imeCommitLens | Measure-Object -Sum).Sum
    insertTextCount  = $insertTextLens.Count
    insertTextLens   = $insertTextLens
    insertTextMax    = ($insertTextLens | Measure-Object -Maximum).Maximum
    setPreviewText   = $previewCount
    deleteLeft       = $deleteLeftCount
    minExpectedBytes = $MinExpectedBytes
    screenshotBefore = @{ meanLuma = $statsBefore.meanLuma; blackFrac = $statsBefore.blackFrac }
    screenshotAfter  = @{ meanLuma = $statsAfter.meanLuma; blackFrac = $statsAfter.blackFrac }
}
Write-EvidenceJson -Dir $ev -FileName "truncation-stats.json" -Data $truncData
Write-StatusLine info ("ime commits: {0} (max len {1}), insertText: {2} (max {3} chars), preview: {4}, deleteLeft: {5}" -f $imeCommitLens.Count, $truncData.imeCommitMax, $insertTextLens.Count, $truncData.insertTextMax, $previewCount, $deleteLeftCount)

# --- evidence-only results (known defect: B1/D3, no pass/fail) ---------------------------
if ($imeCommitLens.Count -gt 0) {
    $clamped = @($imeCommitLens | Where-Object { $_ -ge 4096 }).Count
    if ($clamped -gt 0) {
        Add-TestResult -Dir $ev -Name "ime-commit-captured" -Status info -Detail "$($imeCommitLens.Count) imeCommit line(s); $clamped at/above the 4096 boundary - compare len= with the pasted payload size to quantify truncation"
    } else {
        Add-TestResult -Dir $ev -Name "ime-commit-captured" -Status info -Detail "$($imeCommitLens.Count) imeCommit line(s), max len $($truncData.imeCommitMax) (below 4096: paste may have arrived in smaller commits)"
    }
    Write-StatusLine pass "imeCommit path captured: $($imeCommitLens.Count) line(s), max len $($truncData.imeCommitMax)"
} elseif ($insertTextLens.Count -gt 0) {
    Add-TestResult -Dir $ev -Name "ime-commit-captured" -Status info -Detail "no native imeCommit line, but $($insertTextLens.Count) ArkTS 'IME insertText' line(s) captured (max $($truncData.insertTextMax) chars) - bridge-level evidence"
    Write-StatusLine warn "no imeCommit line; captured $($insertTextLens.Count) insertText line(s) instead"
} else {
    Add-TestResult -Dir $ev -Name "ime-commit-captured" -Status warn -Detail "no imeCommit / IME insertText line captured - the paste likely went through the hardware clipboard path (Ctrl+V bypasses the IME bridge); retry via the IME panel"
    Write-StatusLine warn "no IME path captured - retry via IME panel, not hardware Ctrl+V"
}

Add-TestResult -Dir $ev -Name "baseline-note" -Status info -Detail "evidence-only scenario: B1/D3 known-defect baseline (napi char[4096] + winit delete-left clamp 32); quantify from truncation-stats.json"

# --- faultlog (crash while handling the paste still counts) ------------------------------
$faultAfter = Get-FaultlogSnapshot
$newFaults = @(Compare-FaultlogSnapshots -Before $faultBefore -After $faultAfter)
if ($newFaults.Count -gt 0) {
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status fail -Detail ("new entries: " + ($newFaults -join ", "))
    Write-StatusLine fail "new faultlog entries: $($newFaults -join ', ')"
    $faultFail = $true
} else {
    Add-TestResult -Dir $ev -Name "no-new-faultlog" -Status pass -Detail "faultlogger/temp unchanged"
    Write-StatusLine pass "no new faultlog entries"
}

Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{
    minExpectedBytes = $MinExpectedBytes
    note = "evidence-only (known defect baseline); human paste via IME path"
}
if ($faultFail) { exit 1 }
Write-StatusLine pass "$scenario : evidence captured ($ev)"
exit 0
