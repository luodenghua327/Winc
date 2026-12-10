# Fork patch discipline audit: every file carrying OHOS-gated changes must be
# registered in its fork's PATCHES.md (drift guard, per fork discipline in AGENTS.md).
# Also pins the winit fork baseline to 0.30.x.
# Exit 0 = all forks clean.

. "$PSScriptRoot\..\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "patches-audit"
$cpp = "$script:PROJECT_ROOT\entry\src\main\cpp"
$ok = $true

# OHOS-related markers that indicate a patched file. `test` appears together with
# ohos in our own cfg(any(target_env = "ohos", test)) relaxations, still registered.
$markers = @('target_env\s*=\s*"ohos"', "ohos_platform", "PRESENT_HOOK", "cfg\(ohos")

function Test-ForkAudit {
    param(
        [Parameter(Mandatory = $true)][string]$ForkDir,   # absolute path of the fork
        [Parameter(Mandatory = $true)][string]$ForkName  # winc | winit | cpui-render
    )
    $patchesFile = Join-Path $ForkDir "PATCHES.md"
    if (-not (Test-Path -LiteralPath $patchesFile)) {
        Write-StatusLine fail "$ForkName has no PATCHES.md"
        return $false
    }
    $patches = Get-Content -LiteralPath $patchesFile -Raw -Encoding UTF8

    # Collect files under the fork containing any marker.
    $files = @()
    foreach ($m in $markers) {
        $hits = Get-ChildItem -Path $ForkDir -Recurse -Include *.rs,*.cpp,*.h,*.toml -File |
            Where-Object { $_.FullName -notmatch "\\target\\" } |
            Select-String -Pattern $m
        foreach ($h in $hits) { $files += $h.Path }
    }
    $files = @($files | Sort-Object -Unique)

    $unregistered = @()
    foreach ($f in $files) {
        $rel = [System.IO.Path]::GetFileName($f)
        # A file is considered registered if its filename (e.g. mod.rs is too
        # generic) or a distinctive path fragment appears in PATCHES.md.
        $frag = ($f -replace [regex]::Escape($ForkDir + "\"), "")
        $registered = $patches.Contains($rel) -or $patches.Contains($frag)
        if (-not $registered) {
            # filename alone too generic? try a 3-segment tail
            $segs = $frag -split "\\"
            if ($segs.Count -ge 3) {
                $tail3 = ($segs[-3..-1] -join "/")
                $tail3b = ($segs[-3..-1] -join "\")
                $registered = $patches.Contains($tail3) -or $patches.Contains($tail3b)
            }
        }
        if (-not $registered) { $unregistered += $frag }
    }

    if ($unregistered.Count -gt 0) {
        Write-StatusLine fail "$ForkName`: $($unregistered.Count) file(s) with OHOS markers not registered in PATCHES.md:"
        $unregistered | ForEach-Object { Write-Host "  $_" }
        return $false
    }
    Write-StatusLine pass "$ForkName`: $($files.Count) OHOS-marked file(s) all registered in PATCHES.md"
    return $true
}

$audits = [ordered]@{
    "winc"        = Test-ForkAudit -ForkDir "$cpp\winc" -ForkName "winc"
    "winit"       = Test-ForkAudit -ForkDir "$cpp\winit" -ForkName "winit"
    "cpui-render" = Test-ForkAudit -ForkDir "$cpp\cpui-render" -ForkName "cpui-render"
}
foreach ($k in $audits.Keys) {
    if ($audits[$k]) { Add-TestResult $Dir "audit-$k" pass "" }
    else { Add-TestResult $Dir "audit-$k" fail "unregistered OHOS-marked files"; $ok = $false }
}

# --- winit fork baseline: must stay 0.30.x (fork = winit 0.30.13; a minor bump is
#     a mechanical rebase, a major bump is a stop-the-line, docs/P1-Progress.md).
$lockFile = "$script:PROJECT_ROOT\entry\src\main\cpp\winc-ohos\Cargo.lock"
if (Test-Path -LiteralPath $lockFile) {
    $lock = Get-Content -LiteralPath $lockFile -Raw -Encoding UTF8
    if ($lock -match '(?ms)^name = "winit"\s*\r?\nversion = "([^"]+)"') {
        $ver = $Matches[1]
        if ($ver -match "^0\.30\.") {
            Write-StatusLine pass "winit fork baseline pinned at $ver"
            Add-TestResult $Dir "winit-baseline" pass $ver
        } else {
            Write-StatusLine fail "winit version in winc-ohos Cargo.lock is $ver (expected 0.30.x) - fork rebase required"
            Add-TestResult $Dir "winit-baseline" fail $ver
            $ok = $false
        }
    } else {
        Write-StatusLine warn "could not parse winit version from winc-ohos Cargo.lock"
        Add-TestResult $Dir "winit-baseline" warn "parse failed"
    }
} else {
    Write-StatusLine warn "winc-ohos Cargo.lock not found"
    Add-TestResult $Dir "winit-baseline" warn "no Cargo.lock"
}

if ($ok) { Write-StatusLine pass "patches-audit gate PASSED"; exit 0 } else { Write-StatusLine fail "patches-audit gate FAILED"; exit 1 }
