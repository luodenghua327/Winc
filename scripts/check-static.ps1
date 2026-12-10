# Master host-side static gate runner.
# Fast set (default): hygiene, patches-audit, cargo-check-forks.
# -All adds the post-build gates: soname-check and timestamp-chain (timestamp-chain
#     runs a full devecocli build).
# -WithTests additionally runs the forks' host unit test suites.
param([switch]$All, [switch]$WithTests)

. "$PSScriptRoot\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "check-static"
$failed = @()

function Invoke-Gate {
    param([scriptblock]$Script, [string]$Name)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $Script
    $code = $LASTEXITCODE
    $sw.Stop()
    if ($code -ne 0) { $script:Failed += $Name }
    Write-StatusLine info ("gate {0} finished in {1:n1}s (exit {2})" -f $Name, $sw.Elapsed.TotalSeconds, $code)
}

Write-StatusLine info "=== fast gates ==="
Invoke-Gate { & powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tests\hygiene.ps1" } "hygiene"
Invoke-Gate { & powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tests\patches-audit.ps1" } "patches-audit"
Invoke-Gate { & powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tests\cargo-check-forks.ps1" $(if ($WithTests) { "-WithTests" }) } "cargo-check-forks"

if ($All) {
    Write-StatusLine info "=== post-build gates ==="
    Invoke-Gate { & powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tests\soname-check.ps1" } "soname-check"
    Invoke-Gate { & powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tests\timestamp-chain.ps1" } "timestamp-chain"
}

Write-EvidenceJson -Dir $Dir -FileName "summary.json" -Data ([ordered]@{
    failed = $failed
    withTests = [bool]$WithTests
    all = [bool]$All
    time = (Get-Date -Format "o")
})

if ($failed.Count -eq 0) {
    Write-StatusLine pass "check-static: ALL GATES PASSED"
    exit 0
} else {
    Write-StatusLine fail "check-static: FAILED gates: $($failed -join ', ')"
    exit 1
}
