# Bibliography zone features and reference-segmenter labels, Rust vs Java.
#
#   pwsh -File .\run-references.ps1 [-Pdf <file.pdf>] [-Keep]

param(
    [string]$Pdf = "",
    [string]$GrobidHome = "",
    [switch]$Keep
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path -Parent $here

if (-not $GrobidHome) {
    $GrobidHome = Join-Path $root "..\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
}
$GrobidHome = (Resolve-Path -LiteralPath $GrobidHome).Path
$Jar = Join-Path (Split-Path -Parent $GrobidHome) "grobid-core-0.9.1-onejar.jar"
$Java = Join-Path (Split-Path -Parent $GrobidHome) "runtime\bin\java.exe"
$pdfalto = Join-Path $GrobidHome "pdfalto\win-64\pdfalto\pdfalto.exe"
if (-not $Pdf) {
    $Pdf = Join-Path $root "..\..\_ref\grobid\grobid-core\src\test\resources\test\0807.3577.pdf"
}
$Pdf = (Resolve-Path -LiteralPath $Pdf).Path

$work = Join-Path $here "work\references"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$base = [System.IO.Path]::GetFileNameWithoutExtension($Pdf)
$alto = Join-Path $work "$base.alto.xml"
$oracleJson = Join-Path $work "$base.oracle.json"

Push-Location (Split-Path -Parent $pdfalto)
& $pdfalto -q -blocks -noImage $Pdf $alto | Out-Null
Pop-Location

& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -out $oracleJson -mode references | Out-Null

Push-Location $root
& cargo run -q -p grobid-cli --release -- references --alto $alto --grobid-home $GrobidHome --compare $oracleJson
$code = $LASTEXITCODE
Pop-Location

if ($code -eq 0) {
    Write-Host "PARITY OK  $base" -ForegroundColor Green
    if (-not $Keep) { Remove-Item -Recurse -Force $work }
    exit 0
}
Write-Host "DIVERGENCE  $base (artifacts in $work)" -ForegroundColor Red
exit 1
