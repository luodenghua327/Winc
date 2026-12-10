# Evidence directory helpers shared by all test scripts.
# Dot-source this file first:  . "$PSScriptRoot\..\common\evidence.ps1"
#
# Conventions (see scripts/README.md):
#   - Every scenario writes its artifacts under
#     docs/tests/evidence/<yyyyMMdd-HHmmss>-<scenario>/
#   - meta.json records environment (host time, device, clock offset, script version)
#   - result.json records assertions (one entry per check)

$script:PROJECT_ROOT = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path

# Creates and returns a fresh evidence directory for a scenario.
function New-EvidenceDir {
    param(
        [Parameter(Mandatory = $true)][string]$Scenario
    )
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $dir = Join-Path $script:PROJECT_ROOT "docs\tests\evidence\$stamp-$Scenario"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    return $dir
}

# Writes/merges a JSON file inside the evidence directory.
function Write-EvidenceJson {
    param(
        [Parameter(Mandatory = $true)][string]$Dir,
        [Parameter(Mandatory = $true)][string]$FileName,
        [Parameter(Mandatory = $true)]$Data
    )
    $path = Join-Path $Dir $FileName
    $Data | ConvertTo-Json -Depth 8 | Out-File -FilePath $path -Encoding utf8 -Append:$false
    return $path
}

# Appends one assertion result to result.json (created on first call).
function Add-TestResult {
    param(
        [Parameter(Mandatory = $true)][string]$Dir,
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][ValidateSet("pass", "fail", "warn", "info")][string]$Status,
        [string]$Detail = ""
    )
    $path = Join-Path $Dir "result.json"
    $entry = [ordered]@{
        name   = $Name
        status = $Status
        detail = $Detail
        time   = (Get-Date -Format "o")
    }
    $all = @()
    if (Test-Path -LiteralPath $path) {
        try {
            $parsed = Get-Content -LiteralPath $path -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($parsed -is [System.Array]) { $all = $parsed }
            elseif ($null -ne $parsed) { $all = @($parsed) }
        } catch {
            $all = @()
        }
    }
    $all += [pscustomobject]$entry
    $all | ConvertTo-Json -Depth 4 | Out-File -FilePath $path -Encoding utf8 -Append:$false
}

# Prints a colored status line (single-line, CI-friendly).
function Write-StatusLine {
    param(
        [Parameter(Mandatory = $true)][ValidateSet("pass", "fail", "warn", "info")][string]$Status,
        [Parameter(Mandatory = $true)][string]$Message
    )
    $tag = @{ pass = "[PASS]"; fail = "[FAIL]"; warn = "[WARN]"; info = "[INFO]" }[$Status]
    $color = @{ pass = "Green"; fail = "Red"; warn = "Yellow"; info = "Gray" }[$Status]
    Write-Host "$tag $Message" -ForegroundColor $color
}

# Saves raw text evidence (hilog excerpts, command output).
function Write-EvidenceText {
    param(
        [Parameter(Mandatory = $true)][string]$Dir,
        [Parameter(Mandatory = $true)][string]$FileName,
        [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text
    )
    $path = Join-Path $Dir $FileName
    [System.IO.File]::WriteAllText($path, $Text, [System.Text.Encoding]::UTF8)
    return $path
}
