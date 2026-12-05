# Differential harness for the segmentation feature stream.
#
#   pwsh -File .\run-segmentation.ps1 [-Pdf <file.pdf>] [-Keep]
#
# pdfalto runs once; the real Java Segmentation consumes that ALTO, and the Rust
# port consumes the same file, so every difference is attributable to the port.

param(
    [string]$Pdf = "",
    [string]$GrobidHome = "",
    [string]$Java = "",
    [string]$Jar = "",
    [switch]$Keep
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path -Parent $here

if (-not $GrobidHome) {
    $GrobidHome = Join-Path $root "..\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
}
$GrobidHome = (Resolve-Path -LiteralPath $GrobidHome).Path
if (-not $Jar) {
    $Jar = Join-Path (Split-Path -Parent $GrobidHome) "grobid-core-0.9.1-onejar.jar"
}
if (-not $Java) {
    $Java = Join-Path (Split-Path -Parent $GrobidHome) "runtime\bin\java.exe"
}
$pdfalto = Join-Path $GrobidHome "pdfalto\win-64\pdfalto\pdfalto.exe"
if (-not $Pdf) {
    $Pdf = Join-Path $root "..\..\_ref\grobid\grobid-core\src\test\resources\org\grobid\core\engines\samplePdf.segmentation.pdf"
    if (-not (Test-Path -LiteralPath $Pdf)) {
        $Pdf = Join-Path $root "..\..\_ref\grobid\grobid-core\src\test\resources\sample3\sample.pdf"
    }
}
$Pdf = (Resolve-Path -LiteralPath $Pdf).Path

$work = Join-Path $here "work\segmentation"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$base = [System.IO.Path]::GetFileNameWithoutExtension($Pdf)
$alto = Join-Path $work "$base.alto.xml"
$oracleJson = Join-Path $work "$base.oracle.json"
$rustJson = Join-Path $work "$base.rust.json"

Push-Location (Split-Path -Parent $pdfalto)
& $pdfalto -q -blocks -noImage $Pdf $alto | Out-Null
Pop-Location

$classpath = "$here\classes;$Jar"
& $Java -cp $classpath JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -out $oracleJson -mode segmentation | Out-Null

Push-Location $root
$env:RUSTFLAGS = ""
$compare = & cargo run -q -p grobid-cli --release -- segmentation `
    --alto $alto --grobid-home $GrobidHome `
    --model (Join-Path $GrobidHome "models\segmentation\model.wapiti") `
    --compare $oracleJson --out $rustJson
Pop-Location
$compare | ForEach-Object { Write-Host $_ }

$diff = Get-Content -LiteralPath $rustJson -Raw | ConvertFrom-Json
$rows = [int]$diff.diff.rows
$matching = [int]$diff.diff.matching
$labels = [int]$diff.labelDiff.rows
$labelMatching = [int]$diff.labelDiff.matching

if ($rows -gt 0 -and $rows -eq $matching -and $labels -eq $labelMatching) {
    Write-Host "PARITY OK  $base  rows=$rows labels=$labels" -ForegroundColor Green
    if (-not $Keep) { Remove-Item -Recurse -Force $work }
    exit 0
}

Write-Host "DIVERGENCE  $base  rows=$rows matching=$matching labels=$labels labelMatching=$labelMatching" -ForegroundColor Red
Write-Host "artifacts kept in $work"
exit 1
