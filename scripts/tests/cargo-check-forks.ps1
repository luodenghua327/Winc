# Fork compilability gate: cargo check for all three forks on host, plus the
# OHOS target check through the winc-ohos glue crate (proves cfg(test) changes
# never break the device build), plus optionally the host unit test suites.
# Exit 0 = everything compiles (and tests pass with -WithTests).
param([switch]$WithTests)

. "$PSScriptRoot\..\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "cargo-check-forks"
$cpp = "$script:PROJECT_ROOT\entry\src\main\cpp"
$ok = $true

function Invoke-LoggedCargo {
    param(
        [Parameter(Mandatory = $true)][string]$WorkDir,
        [Parameter(Mandatory = $true)][string[]]$CargoArgs,
        [Parameter(Mandatory = $true)][string]$Label
    )
    $logFile = (Join-Path $Dir ($Label -replace "[^a-zA-Z0-9_-]", "_")) + ".log"
    Write-StatusLine info "cargo $($CargoArgs -join ' ')  [$Label]"
    $output = & cargo @CargoArgs 2>&1
    $text = ($output | ForEach-Object { "$_" }) -join "`r`n"
    [System.IO.File]::WriteAllText($logFile, $text, [System.Text.Encoding]::UTF8)
    if ($LASTEXITCODE -ne 0) {
        # Show the tail of the failure for immediate feedback.
        $tail = ($text -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 15)
        Write-StatusLine fail "$Label failed (exit $LASTEXITCODE), log: $logFile"
        $tail | ForEach-Object { Write-Host "  $_" -ForegroundColor DarkGray }
        return $false
    }
    Write-StatusLine pass "$Label"
    return $true
}

# --- Host checks (Windows variant) ---
$checks = [ordered]@{
    "winc-host"       = @{ dir = "$cpp\winc"; args = @("check", "-p", "winc-app") }
    "winit-host"      = @{ dir = "$cpp\winit"; args = @("check") }
    "cpui-render"     = @{ dir = "$cpp\cpui-render"; args = @("check") }
}

# --- OHOS target check via the glue crate (aarch64 real device ABI).
#     Covers winc-app + winit ohos backend + cpui-render in one graph, the same
#     graph the CMake device build compiles. Check does not link.
$checks["winc-ohos-target"] = @{ dir = "$cpp\winc-ohos"; args = @("check", "--target", "aarch64-unknown-linux-ohos") }

foreach ($label in $checks.Keys) {
    $c = $checks[$label]
    Push-Location $c.dir
    try {
        $r = Invoke-LoggedCargo -WorkDir $c.dir -CargoArgs $c.args -Label $label
    } finally {
        Pop-Location
    }
    if ($r) { Add-TestResult $Dir $label pass "" }
    else { Add-TestResult $Dir $label fail "see log"; $ok = $false }
}

# --- Host unit test suites (the regression tests added to the forks) ---
if ($WithTests) {
    $suites = [ordered]@{
        "winc-app-tests"  = @{ dir = "$cpp\winc"; args = @("test", "-p", "winc-app", "--lib") }
        "winit-tests"     = @{ dir = "$cpp\winit"; args = @("test", "--lib") }
    }
    foreach ($label in $suites.Keys) {
        $s = $suites[$label]
        Push-Location $s.dir
        try {
            $r = Invoke-LoggedCargo -WorkDir $s.dir -CargoArgs $s.args -Label $label
        } finally {
            Pop-Location
        }
        if ($r) { Add-TestResult $Dir $label pass "" }
        else { Add-TestResult $Dir $label fail "see log"; $ok = $false }
    }
}

if ($ok) { Write-StatusLine pass "cargo-check-forks gate PASSED"; exit 0 } else { Write-StatusLine fail "cargo-check-forks gate FAILED"; exit 1 }
