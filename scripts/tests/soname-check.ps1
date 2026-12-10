# ELF packaging gate (P0 historical bug regression):
#   - libwinc_ohos.so must carry SONAME=libwinc_ohos.so. Without it lld embeds a
#     Windows absolute path in DT_NEEDED and device dlopen fails (docs/P0-Progress-Windows-Phase.md).
#   - No DT_NEEDED entry may contain a Windows path (drive letter / backslash).
#   - libentry.so must NEEDED libwinc_ohos.so by bare soname.
# Run after `devecocli build`. Exit 0 = packaging clean.
param(
    [string]$SoPath,       # explicit path to libwinc_ohos.so (else auto-discovered)
    [string]$EntrySoPath,  # explicit path to libentry.so (else auto-discovered)
    [string]$ReadelfPath   # explicit llvm-readelf.exe (else resolved from cargo config / defaults)
)

. "$PSScriptRoot\..\common\evidence.ps1"

$Dir = New-EvidenceDir -Scenario "soname-check"
$ok = $true

# --- Resolve llvm-readelf ---
function Find-Readelf {
    param([string]$Explicit)
    if ($Explicit -and (Test-Path -LiteralPath $Explicit)) { return (Resolve-Path $Explicit).Path }
    # Single source of truth: the linker path hardcoded in winc-ohos/.cargo/config.toml.
    $cfg = "$script:PROJECT_ROOT\entry\src\main\cpp\winc-ohos\.cargo\config.toml"
    if (Test-Path -LiteralPath $cfg) {
        $raw = Get-Content -LiteralPath $cfg -Raw -Encoding UTF8
        if ($raw -match '"?([A-Za-z]:[^"\r\n]*llvm)\\bin\\clang\.exe"?') {
            $bin = $Matches[1] + "\bin"
            $cand = Join-Path $bin "llvm-readelf.exe"
            if (Test-Path -LiteralPath $cand) { return $cand }
        }
    }
    foreach ($cand in @(
        "D:\DevEco Studio\sdk\default\openharmony\native\llvm\bin\llvm-readelf.exe",
        "C:\Program Files\Huawei\DevEco Studio\sdk\default\openharmony\native\llvm\bin\llvm-readelf.exe"
    )) {
        if (Test-Path -LiteralPath $cand) { return $cand }
    }
    $cmd = Get-Command llvm-readelf -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    throw "llvm-readelf.exe not found; pass -ReadelfPath."
}

# --- Auto-discover build artifacts ---
function Find-BuiltSo {
    param([string]$Name)
    $roots = @(
        "$script:PROJECT_ROOT\entry\build",
        "$script:PROJECT_ROOT\entry\src\main\cpp\winc-ohos\target"
    )
    foreach ($r in $roots) {
        if (-not (Test-Path -LiteralPath $r)) { continue }
        $found = Get-ChildItem -Path $r -Recurse -Filter $Name -File -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -notmatch "\\\\.cargo\\\\" }
        if ($found) {
            # Prefer the most recently built copy.
            return ($found | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
        }
    }
    return $null
}

$readelf = Find-Readelf -Explicit $ReadelfPath
Write-StatusLine info "readelf: $readelf"

$so = if ($SoPath) { $SoPath } else { Find-BuiltSo "libwinc_ohos.so" }
if (-not $so -or -not (Test-Path -LiteralPath $so)) {
    Write-StatusLine fail "libwinc_ohos.so not found; run devecocli build first or pass -SoPath"
    Add-TestResult $Dir "so-found" fail "not found"
    exit 1
}
Write-StatusLine info "target so: $so"

$entrySo = if ($EntrySoPath) { $EntrySoPath } else { Find-BuiltSo "libentry.so" }

# --- Analyze one .so's dynamic section ---
function Get-DynamicInfo {
    param([string]$File)
    $out = & $readelf "-d" $File 2>&1
    $lines = @($out | ForEach-Object { "$_" })
    $soname = $null
    $needed = @()
    foreach ($l in $lines) {
        # llvm-readelf -d line format (label precedes the bracketed value):
        #   0x...e (SONAME)       Library soname: [libwinc_ohos.so]
        #   0x...1 (NEEDED)       Shared library: [libc.so]
        if ($l -match "\(SONAME\).*\[(.+?)\]") { $soname = $Matches[1].Trim() }
        elseif ($l -match "\(NEEDED\).*\[(.+?)\]") { $needed += $Matches[1].Trim() }
    }
    return [pscustomobject]@{ soname = $soname; needed = $needed; raw = ($lines -join "`r`n") }
}

$info = Get-DynamicInfo -File $so
Write-EvidenceText -Dir $Dir -FileName "libwinc_ohos_dyn.txt" -Text $info.raw

# 1. SONAME present and correct
if ($info.soname -eq "libwinc_ohos.so") {
    Write-StatusLine pass "SONAME = libwinc_ohos.so"
    Add-TestResult $Dir "soname" pass ""
} else {
    Write-StatusLine fail "SONAME is '$($info.soname)' (expected 'libwinc_ohos.so') - device dlopen will fail (P0 bug)"
    Add-TestResult $Dir "soname" fail "got '$($info.soname)'"
    $ok = $false
}

# 2. No Windows paths in DT_NEEDED
$badNeeded = @($info.needed | Where-Object { $_ -match "[A-Za-z]:[\\/]" -or $_ -match "\\\\" })
if ($badNeeded.Count -gt 0) {
    Write-StatusLine fail "DT_NEEDED contains Windows paths: $($badNeeded -join ', ')"
    Add-TestResult $Dir "needed-paths" fail ($badNeeded -join "; ")
    $ok = $false
} else {
    Write-StatusLine pass "DT_NEEDED clean ($($info.needed.Count) entries: $($info.needed -join ', '))"
    Add-TestResult $Dir "needed-paths" pass ($info.needed -join ", ")
}

# 3. libentry.so links against the bare soname
if ($entrySo) {
    $einfo = Get-DynamicInfo -File $entrySo
    Write-EvidenceText -Dir $Dir -FileName "libentry_dyn.txt" -Text $einfo.raw
    if ($einfo.needed -contains "libwinc_ohos.so") {
        Write-StatusLine pass "libentry.so NEEDED libwinc_ohos.so (bare soname)"
        Add-TestResult $Dir "entry-needed" pass ""
    } else {
        Write-StatusLine fail "libentry.so does not NEEDED libwinc_ohos.so by soname: $($einfo.needed -join ', ')"
        Add-TestResult $Dir "entry-needed" fail ($einfo.needed -join "; ")
        $ok = $false
    }
} else {
    Write-StatusLine warn "libentry.so not found (build first); skipped entry check"
    Add-TestResult $Dir "entry-needed" warn "libentry.so not found"
}

Write-EvidenceJson -Dir $Dir -FileName "so.json" -Data ([ordered]@{
    so = $so; soname = $info.soname; needed = $info.needed; entrySo = $entrySo
})

if ($ok) { Write-StatusLine pass "soname-check gate PASSED"; exit 0 } else { Write-StatusLine fail "soname-check gate FAILED"; exit 1 }
