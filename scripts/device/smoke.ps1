# smoke.ps1 - full-auto build -> deploy -> launch smoke test on the real device.
#
# Historically this single flow catches: emulator black-screen misverification,
# SONAME-missing dlopen failure (P0), stale .so, startup crash (AGENTS.md,
# docs/P0-*.md, docs/P1-*.md).
#
# Usage:
#   .\smoke.ps1 -Target 192.168.x.x:5555   # wireless debug port (per-session, shown on device)
#   .\smoke.ps1 -SkipBuild                 # reuse existing HAP: deploy + launch + assert
#   .\smoke.ps1 -SkipBuild -SkipDeploy     # app already installed: launch + assert only
#
# Assertions (result.json):
#   build / deploy exit 0; screenshot NOT pure black; hilog stream contains the
#   `winc.p1` tag; zero new faultlog entries (crash/freeze).
param(
    [string]$Target,          # ip:port for `hdc tconn` (wireless debugging)
    [string]$Serial,          # explicit serial when several devices are connected
    [string]$HdcPath,
    [switch]$SkipBuild,       # skip `devecocli build`
    [switch]$SkipDeploy,      # skip `devecocli run --skip-build`, launch via `aa start`
    [double]$LumaThreshold = 12.0,
    [double]$BlackFracMax = 0.995
)

. "$PSScriptRoot\..\common\evidence.ps1"
. "$PSScriptRoot\..\common\device.ps1"

$scenario = "smoke"
$ev = New-EvidenceDir $scenario
$fails = 0

function Resolve-Devecocli {
    $cmd = Get-Command devecocli -ErrorAction SilentlyContinue
    if (-not $cmd) { throw "devecocli not found on PATH." }
    return $cmd.Source
}

Connect-Device -Target $Target -Serial $Serial -HdcPath $HdcPath | Out-Null
Assert-RealDevice | Out-Null

# --- 1. build (optional) -----------------------------------------------------
if (-not $SkipBuild) {
    Write-StatusLine info "devecocli build (cargo -> CMake -> HAP) ..."
    $buildLog = Join-Path $ev "build.log"
    $devecocli = Resolve-Devecocli
    Push-Location $script:PROJECT_ROOT
    try {
        $output = & $devecocli build 2>&1
        $code = $LASTEXITCODE
    } finally { Pop-Location }
    ($output | ForEach-Object { "$_" }) | Out-File -FilePath $buildLog -Encoding utf8
    if ($code -ne 0) {
        Add-TestResult -Dir $ev -Name "build" -Status fail -Detail "devecocli build exit=$code (see build.log)"
        Write-StatusLine fail "build failed, log: $buildLog"
        exit 1
    }
    Add-TestResult -Dir $ev -Name "build" -Status pass
    Write-StatusLine pass "build ok"
}

# --- 2. faultlog baseline + hilog capture ------------------------------------
# Kill any running instance first: `aa start` on a running app is a log-less
# no-op, and the smoke assertions need fresh startup lines in the stream.
Write-StatusLine info "force-stopping any running instance for a clean launch"
Stop-TestApp
Start-Sleep -Milliseconds 800

$faultBefore = Get-FaultlogSnapshot
$hilogFile = Join-Path $ev "hilog.txt"
$hilogProc = Start-HilogCapture -OutFile $hilogFile

# --- 3. deploy + launch ------------------------------------------------------
if (-not $SkipDeploy) {
    Write-StatusLine info "devecocli run --skip-build (deploy + launch) ..."
    $deployLog = Join-Path $ev "deploy.log"
    $devecocli = Resolve-Devecocli
    Push-Location $script:PROJECT_ROOT
    try {
        $output = & $devecocli run --skip-build 2>&1
        $code = $LASTEXITCODE
    } finally { Pop-Location }
    ($output | ForEach-Object { "$_" }) | Out-File -FilePath $deployLog -Encoding utf8
    if ($code -ne 0) {
        Stop-HilogCapture -Process $hilogProc
        Add-TestResult -Dir $ev -Name "deploy" -Status fail -Detail "devecocli run exit=$code (see deploy.log)"
        Write-StatusLine fail "deploy failed, log: $deployLog"
        exit 1
    }
    Add-TestResult -Dir $ev -Name "deploy" -Status pass
    Write-StatusLine pass "deploy ok"
} else {
    Write-StatusLine info "-SkipDeploy: launching installed app via aa start"
    Start-TestApp
}

Start-Sleep -Seconds 5

# --- 4. screenshot must not be pure black ------------------------------------
$shot = Join-Path $ev "launch.jpeg"
Get-DeviceScreenshot -LocalPath $shot | Out-Null
$stats = Get-ScreenshotStats -ImagePath $shot
Write-EvidenceJson -Dir $ev -FileName "screenshot-stats.json" -Data $stats
$detail = "meanLuma=$($stats.meanLuma) blackFrac=$($stats.blackFrac) (thresholds: luma>$LumaThreshold, blackFrac<$BlackFracMax)"
if (($stats.meanLuma -le $LumaThreshold) -or ($stats.blackFrac -ge $BlackFracMax)) {
    $fails++
    Add-TestResult -Dir $ev -Name "screenshot-not-black" -Status fail -Detail $detail
    Write-StatusLine fail "screenshot looks black: $detail"
} else {
    Add-TestResult -Dir $ev -Name "screenshot-not-black" -Status pass -Detail $detail
    Write-StatusLine pass "screenshot ok: $detail"
}

# --- 5. hilog must contain the app tag ---------------------------------------
Stop-HilogCapture -Process $hilogProc
$tagHits = 0
if (Test-Path -LiteralPath $hilogFile) {
    $tagHits = @(Select-String -LiteralPath $hilogFile -SimpleMatch "winc.p1").Count
}
if ($tagHits -gt 0) {
    Add-TestResult -Dir $ev -Name "hilog-tag" -Status pass -Detail "$tagHits line(s) with tag winc.p1"
    Write-StatusLine pass "hilog ok: $tagHits winc.p1 line(s)"
} else {
    $fails++
    Add-TestResult -Dir $ev -Name "hilog-tag" -Status fail -Detail "no winc.p1 line in hilog stream (native side not running, or capture broken)"
    Write-StatusLine fail "hilog has no winc.p1 lines"
}

# --- 6. no new faultlog entries ----------------------------------------------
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

# --- wrap up ------------------------------------------------------------------
Write-DeviceEvidenceMeta -Dir $ev -Scenario $scenario -Extra @{ skipBuild = [bool]$SkipBuild; skipDeploy = [bool]$SkipDeploy }
if ($fails -gt 0) {
    Write-StatusLine fail "$scenario : $fails assertion(s) FAILED ($ev)"
    exit 1
}
Write-StatusLine pass "$scenario : all assertions passed ($ev)"
exit 0
