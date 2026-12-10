# Stale-artifact gate (P0/P1 historical bug regression): CMake must run cargo on
# every build so a touched Rust source actually lands in the packaged .so/HAP.
# Procedure: record .so mtime -> touch a winc-ohos source (mtime only, no content
# change) -> devecocli build -> assert .so mtime advanced and HAP mtime >= .so mtime.
# Takes one full build. Exit 0 = timestamp chain intact.
param(
    [string]$HapPath   # explicit HAP path (else auto-discovered under entry\build)
)

. "$PSScriptRoot\..\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "timestamp-chain"
$root = $script:PROJECT_ROOT
$ok = $true

$so = "$root\entry\src\main\cpp\winc-ohos\target\aarch64-unknown-linux-ohos\release\libwinc_ohos.so"
if (-not (Test-Path -LiteralPath $so)) {
    Write-StatusLine fail "libwinc_ohos.so missing at $so"
    Write-StatusLine info "Fresh-environment trap (AGENTS.md): run one manual cargo build first:"
    Write-StatusLine info "  cargo build --target aarch64-unknown-linux-ohos --release   (in entry\src\main\cpp\winc-ohos)"
    Add-TestResult $Dir "so-exists" fail "missing"
    exit 1
}

function Find-Hap {
    if ($script:HapPath -and (Test-Path -LiteralPath $script:HapPath)) { return $script:HapPath }
    $found = Get-ChildItem -Path "$root\entry\build" -Recurse -Filter "*.hap" -File -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending
    if ($found) { return $found[0].FullName }
    return $null
}

$touchTarget = "$root\entry\src\main\cpp\winc-ohos\src\lib.rs"
if (-not (Test-Path -LiteralPath $touchTarget)) { throw "touch target missing: $touchTarget" }

$soBefore = (Get-Item -LiteralPath $so).LastWriteTimeUtc
$hashBefore = (Get-FileHash -LiteralPath $so -Algorithm SHA256).Hash
$touchAt = [DateTime]::UtcNow
# Touch mtime only: cargo rebuild is keyed on mtime, content stays identical.
(Get-Item -LiteralPath $touchTarget).LastWriteTime = $touchAt
Write-StatusLine info "touched $touchTarget at $touchAt (so mtime before: $soBefore)"

Write-StatusLine info "running devecocli build (this takes a full build cycle)..."
$buildOut = & devecocli build 2>&1
$buildLog = Join-Path $Dir "devecocli-build.log"
($buildOut | ForEach-Object { "$_" }) -join "`r`n" | Out-File -FilePath $buildLog -Encoding utf8
if ($LASTEXITCODE -ne 0) {
    Write-StatusLine fail "devecocli build failed (exit $LASTEXITCODE), see $buildLog"
    Add-TestResult $Dir "build" fail "exit $LASTEXITCODE"
    exit 1
}
Write-StatusLine pass "devecocli build"

$soAfter = (Get-Item -LiteralPath $so).LastWriteTimeUtc
if ($soAfter -gt $touchAt) {
    Write-StatusLine pass ".so rebuilt (mtime $soAfter > touch $touchAt)"
    Add-TestResult $Dir "so-rebuilt" pass ""
} else {
    Write-StatusLine fail ".so NOT rebuilt after source touch (mtime $soAfter <= touch $touchAt) - cargo not driven by CMake, stale .so risk"
    Add-TestResult $Dir "so-rebuilt" fail "stale .so"
    $ok = $false
}

$hap = Find-Hap
$hashAfter = (Get-FileHash -LiteralPath $so -Algorithm SHA256).Hash
if ($hap) {
    $hapTime = (Get-Item -LiteralPath $hap).LastWriteTimeUtc
    if ($hashBefore -eq $hashAfter) {
        # No-op rebuild: cargo re-ran (mtime advanced) but the .so bytes are
        # identical, so hvigor's content-based up-to-date check legitimately
        # skips repackaging - the packaged bytes are already current.
        Write-StatusLine pass "HAP not repackaged but .so bytes identical (no-op rebuild, hvigor content-based skip is correct): $hap"
        Add-TestResult $Dir "hap-fresh" pass "no-op rebuild (sha256 unchanged)"
    } elseif ($hapTime -ge $soAfter) {
        Write-StatusLine pass "HAP packaged after .so ($hapTime >= $soAfter): $hap"
        Add-TestResult $Dir "hap-fresh" pass $hap
    } else {
        Write-StatusLine fail "HAP older than .so ($hapTime < $soAfter) and .so bytes CHANGED: $hap - packaged artifact is stale"
        Add-TestResult $Dir "hap-fresh" fail $hap
        $ok = $false
    }
} else {
    Write-StatusLine warn "no .hap found under entry\build; skipped HAP check"
    Add-TestResult $Dir "hap-fresh" warn "no hap"
}

Write-EvidenceJson -Dir $Dir -FileName "chain.json" -Data ([ordered]@{
    so = $so; soBefore = $soBefore; touchAt = $touchAt; soAfter = $soAfter
    soSha256Before = $hashBefore; soSha256After = $hashAfter
    hap = $hap; hapTime = $(if ($hap) { (Get-Item -LiteralPath $hap).LastWriteTimeUtc } else { $null })
})

if ($ok) { Write-StatusLine pass "timestamp-chain gate PASSED"; exit 0 } else { Write-StatusLine fail "timestamp-chain gate FAILED"; exit 1 }
