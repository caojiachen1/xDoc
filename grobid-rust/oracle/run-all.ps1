# Run every parity lane in sequence. Each lane exits non-zero on a mismatch
# (the scripts assert internally), so the first failure stops the run.
#
#   pwsh -File .\run-all.ps1 [-Keep]

param(
    [switch]$Keep
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $here

$lanes = @(
    "run-textutils.ps1",
    "run-date.ps1",
    "run-author.ps1",
    "run-affiliation.ps1",
    "run-citation.ps1",
    "run-funding.ps1",
    "run-segmentation.ps1",
    "run-pipeline.ps1",
    "run-zones.ps1",
    "run-fulltext.ps1",
    "run-references.ps1",
    "run-corpus.ps1"
)

foreach ($lane in $lanes) {
    Write-Output "=== $lane"
    Push-Location $here
    & (Join-Path $here $lane) -Keep:$Keep
    $code = $LASTEXITCODE
    Pop-Location
    if ($code -ne 0) {
        throw "$lane failed with exit code $code"
    }
}

Pop-Location
Write-Output "all lanes passed"
