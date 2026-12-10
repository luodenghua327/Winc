# Code hygiene gate: TEMP-DIAG leftovers, flexGrow misuse, Winc-dev pollution,
# repo leftovers, ArkTS lint.
# Exit 0 = all hard checks pass; warnings do not fail unless -Strict.
param([switch]$Strict)

. "$PSScriptRoot\..\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "hygiene"
$ok = $true

# --- 1. TEMP-DIAG markers (x86_64 emulator black-screen diagnostics; marked
#        "remove after acceptance". Warning until the emulator issue is formally
#        closed; then run with -Strict to make it fatal.
$tempDiag = @(Get-ChildItem -Path "$script:PROJECT_ROOT\entry\src\main\cpp" -Recurse -Include *.cpp,*.h |
    Select-String -Pattern "TEMP-DIAG" -SimpleMatch)
if ($tempDiag.Count -gt 0) {
    $msg = "$($tempDiag.Count) TEMP-DIAG marker(s) remain: " + (($tempDiag | ForEach-Object { "$($_.Path):$($_.LineNumber)" }) -join "; ")
    if ($Strict) { Write-StatusLine fail $msg; $ok = $false; Add-TestResult $Dir "temp-diag" fail $msg }
    else { Write-StatusLine warn $msg; Add-TestResult $Dir "temp-diag" warn $msg }
} else {
    Write-StatusLine pass "no TEMP-DIAG markers"
    Add-TestResult $Dir "temp-diag" pass ""
}

# --- 2. flexGrow usage in .ets (historical pitfall: must use layoutWeight(1), docs/P1-Progress.md)
#     Match the chained attribute call only, so comments mentioning "flexGrow" don't trip it.
$flex = @(Get-ChildItem -Path "$script:PROJECT_ROOT\entry\src\main\ets" -Recurse -Include *.ets |
    Select-String -Pattern "\.flexGrow\s*\(")
if ($flex.Count -gt 0) {
    $msg = "flexGrow found in .ets (use layoutWeight(1) instead): " + (($flex | ForEach-Object { "$($_.Path):$($_.LineNumber)" }) -join "; ")
    Write-StatusLine fail $msg; $ok = $false; Add-TestResult $Dir "flex-grow-lint" fail $msg
} else {
    Write-StatusLine pass "no flexGrow in .ets"
    Add-TestResult $Dir "flex-grow-lint" pass ""
}

# --- 3. Winc-dev read-only clone must be pristine
$dirty = & git -C "$script:PROJECT_ROOT\Winc-dev" status --porcelain 2>$null
if ("$dirty".Trim()) {
    Write-StatusLine fail "Winc-dev (read-only upstream clone) is dirty:"; $dirty | ForEach-Object { Write-Host "  $_" }
    $ok = $false; Add-TestResult $Dir "winc-dev-pristine" fail ($dirty -join "; ")
} else {
    Write-StatusLine pass "Winc-dev pristine"
    Add-TestResult $Dir "winc-dev-pristine" pass ""
}

# --- 4. Repo leftovers (informational)
foreach ($leftover in @("null", "Winc-dev-20261204-1522.zip")) {
    $p = Join-Path $script:PROJECT_ROOT $leftover
    if (Test-Path -LiteralPath $p) {
        Write-StatusLine warn "repo leftover present: $leftover"
        Add-TestResult $Dir "repo-leftover" warn $leftover
    }
}

# --- 5. ArkTS strict lint on the only page
$ets = "$script:PROJECT_ROOT\entry\src\main\ets\pages\Index.ets"
$lintOut = & devecocli check arkts $ets 2>&1
Write-EvidenceText -Dir $Dir -FileName "arkts-lint.txt" -Text (($lintOut | ForEach-Object { "$_" }) -join "`r`n")
if ($LASTEXITCODE -eq 0) {
    Write-StatusLine pass "devecocli check arkts Index.ets"
    Add-TestResult $Dir "arkts-lint" pass ""
} else {
    Write-StatusLine fail "devecocli check arkts failed (exit $LASTEXITCODE), see $Dir\arkts-lint.txt"
    $ok = $false; Add-TestResult $Dir "arkts-lint" fail "exit $LASTEXITCODE"
}

if ($ok) { Write-StatusLine pass "hygiene gate PASSED"; exit 0 } else { Write-StatusLine fail "hygiene gate FAILED"; exit 1 }
