# stuck-modifier.ps1 - modifier self-tracking / stuck-Ctrl regression (automated).
#
# Fragile point (plan / xcomp.cpp): the C++ side self-tracks modifier state in
# g_modifiers (OH_NativeXComponent_GetKeyEventModifierKeyStates is unreliable
# there). If Ctrl is held while focus is stolen (file picker opens), the
# key-up can be lost and there is NO reset logic -> Ctrl stays stuck forever.
#
# Probe design: xcomp.cpp only logs `modifier keycode=... mods=0x...` for keys
# that carry a modifier bit, so a bare Shift/Alt tap is used as the readout of
# g_modifiers:
#   baseline probe : Shift tap (2047) -> `... 2047 down mods=0x2` expected (clean)
#   repro          : ONE uinput call `-d 2072 -d 2031 -u 2031` (Ctrl down, o
#                    down/up, Ctrl never released in the call) -> picker opens
#                    -> Esc -> click editor
#   readout probe  : Alt tap (2046) -> `... 2046 down mods=0x4` clean;
#                    0x5 (CTRL bit set) = stuck modifier reproduced
#   recovery probe : explicit Ctrl tap, then Shift tap -> proves a manual
#                    modifier tap clears the stuck state
#
# IMPORTANT: a FAIL here is the pinned KNOWN-DEFECT BASELINE (README.md),
# not a new regression.
#
# Usage: .\stuck-modifier.ps1 -Target 192.168.x.x:5555 [-Cycles 3]
param(
    [string]$Target,
    [string]$Serial,
    [string]$HdcPath,
    [int]$Cycles = 1,
    [int]$ClickX = 1560,
    [int]$ClickY = 1040,
    [int]$ShiftKey = 2047,        # KEYCODE_SHIFT_LEFT
    [int]$AltKey = 2046,          # KEYCODE_ALT_RIGHT
    [int]$CtrlKey = 2072,         # KEYCODE_CTRL_LEFT
    [int]$OpenKey = 2031,         # KEYCODE_O
    [int]$LetterKey = 2017,       # KEYCODE_A (behavioral evidence after Esc)
    [int]$EscKey = 2070,          # KEYCODE_ESCAPE
    [switch]$NoLaunch
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "stuck-modifier"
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

# --- run probe cycles -----------------------------------------------------------
for ($i = 1; $i -le $Cycles; $i++) {
    Send-DeviceTouch -X $ClickX -Y $ClickY          # focus the editor
    Start-Sleep -Milliseconds 500
    Send-DeviceKey -KeyCode $ShiftKey               # baseline probe
    Start-Sleep -Milliseconds 400

    # repro: Ctrl held while the picker opens; Ctrl key-up intentionally never
    # injected (single uinput call, no -u for Ctrl)
    Invoke-DeviceShell "uinput -K -d $CtrlKey -d $OpenKey -u $OpenKey" | Out-Null
    Start-Sleep -Milliseconds 1800                  # picker opens, focus stolen
    Send-DeviceKey -KeyCode $EscKey                 # close the picker
    Start-Sleep -Milliseconds 600
    Send-DeviceTouch -X $ClickX -Y $ClickY
    Start-Sleep -Milliseconds 400

    Send-DeviceKey -KeyCode $LetterKey              # behavioral: with stuck Ctrl this is Ctrl+A, not 'a'
    Start-Sleep -Milliseconds 400
    $shot = Join-Path $ev "cycle$i-letter.jpeg"
    Get-DeviceScreenshot -LocalPath $shot | Out-Null

    Send-DeviceKey -KeyCode $AltKey                 # readout probe
    Start-Sleep -Milliseconds 400

    Send-DeviceKey -KeyCode $CtrlKey                # recovery: explicit Ctrl tap
    Start-Sleep -Milliseconds 400
    Send-DeviceKey -KeyCode $ShiftKey               # recovery check probe
    Start-Sleep -Milliseconds 400
    Write-StatusLine info "cycle $i/$Cycles done"
}

Stop-HilogCapture -Process $hilogProc

# --- analyze g_modifiers readouts -------------------------------------------------
# Every cycle emits, in order: shift-down (baseline), alt-down (readout),
# shift-down (recovery check). Letter/ctrl lines are not Shift/Alt probes.
$shiftDown = @(); $altDown = @()
if (Test-Path -LiteralPath $hilogFile) {
    $rxShift = 'modifier keycode=' + $ShiftKey + ' down mods=0x([0-9a-fA-F]+)'
    $rxAlt   = 'modifier keycode=' + $AltKey + ' down mods=0x([0-9a-fA-F]+)'
    foreach ($m in (Select-String -LiteralPath $hilogFile -Pattern $rxShift)) {
        $shiftDown += [Convert]::ToInt32($m.Matches[0].Groups[1].Value, 16)
    }
    foreach ($m in (Select-String -LiteralPath $hilogFile -Pattern $rxAlt)) {
        $altDown += [Convert]::ToInt32($m.Matches[0].Groups[1].Value, 16)
    }
}

$probeData = [ordered]@{
    cycles = $Cycles
    ctrlBit = 0x1
    expectedCleanShift = 0x2
    expectedCleanAlt = 0x4
    shiftDownMods = $shiftDown
    altDownMods = $altDown
}
Write-EvidenceJson -Dir $ev -FileName "modifier-probes.json" -Data $probeData

for ($i = 0; $i -lt $Cycles; $i++) {
    $baseline = $shiftDown[2 * $i]        # may be $null if capture missed
    $readout = $altDown[$i]
    $recovery = $shiftDown[2 * $i + 1]

    if ($null -ne $baseline) {
        if (($baseline -band 0x1) -ne 0) {
            Add-TestResult -Dir $ev -Name "baseline-clean-cycle$($i+1)" -Status warn -Detail ("baseline Shift probe already has CTRL bit: 0x{0:x}" -f $baseline)
        } else {
            Add-TestResult -Dir $ev -Name "baseline-clean-cycle$($i+1)" -Status pass -Detail ("baseline mods=0x{0:x}" -f $baseline)
        }
    }

    if ($null -eq $readout) {
        $fails++
        Add-TestResult -Dir $ev -Name "stuck-ctrl-cycle$($i+1)" -Status fail -Detail "Alt readout probe not found in hilog (capture or injection broken)"
        Write-StatusLine fail "cycle $($i+1): no Alt probe line in hilog"
    } elseif (($readout -band 0x1) -ne 0) {
        $fails++
        Add-TestResult -Dir $ev -Name "stuck-ctrl-cycle$($i+1)" -Status fail -Detail ("STUCK MODIFIER REPRODUCED (KNOWN-DEFECT BASELINE, see README): Alt probe mods=0x{0:x}, CTRL bit set after picker focus-steal" -f $readout)
        Write-StatusLine fail ("cycle {0}: Ctrl stuck (Alt probe mods=0x{1:x}) - known defect baseline" -f ($i+1), $readout)
    } else {
        Add-TestResult -Dir $ev -Name "stuck-ctrl-cycle$($i+1)" -Status pass -Detail ("Alt probe mods=0x{0:x}: no stuck Ctrl after picker focus-steal" -f $readout)
        Write-StatusLine pass ("cycle {0}: no stuck Ctrl (Alt probe mods=0x{1:x})" -f ($i+1), $readout)
    }

    if ($null -ne $recovery) {
        if (($recovery -band 0x1) -ne 0) {
            Add-TestResult -Dir $ev -Name "recovery-cycle$($i+1)" -Status warn -Detail ("explicit Ctrl tap did NOT clear CTRL bit: mods=0x{0:x}" -f $recovery)
        } else {
            Add-TestResult -Dir $ev -Name "recovery-cycle$($i+1)" -Status pass -Detail ("explicit Ctrl tap cleared state: mods=0x{0:x}" -f $recovery)
        }
    }
}

# --- faultlog -----------------------------------------------------------------------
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

Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{
    cycles = $Cycles; clickX = $ClickX; clickY = $ClickY
    note = "fail on stuck-ctrl-* = pinned known-defect baseline, not a new regression"
}
if ($fails -gt 0) {
    Write-StatusLine fail "$scenario : $fails assertion(s) FAILED ($ev)"
    exit 1
}
Write-StatusLine pass "$scenario : all assertions passed ($ev)"
exit 0
