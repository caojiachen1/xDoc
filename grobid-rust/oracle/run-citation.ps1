# CitationParser parity: features, labels, extracted records and the full
# processingStringMultiple post-processing path, Rust vs Java.
#
#   pwsh -File .\run-citation.ps1 [-Pdf <file.pdf>] [-Keep]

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

$work = Join-Path $here "work\citation"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$base = [System.IO.Path]::GetFileNameWithoutExtension($Pdf)
$alto = Join-Path $work "$base.alto.xml"
$references = Join-Path $work "$base.references.json"
$features = Join-Path $work "$base.features.json"
$records = Join-Path $work "$base.records.json"
$process = Join-Path $work "$base.process.json"
$refs = Join-Path $work "$base.refs.txt"

Push-Location (Split-Path -Parent $pdfalto)
& $pdfalto -q -blocks -noImage $Pdf $alto | Out-Null
Pop-Location

& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -out $references -mode references | Out-Null
$parsed = Get-Content -LiteralPath $references -Raw | ConvertFrom-Json
$lines = $parsed.entries | ForEach-Object { ($_.text -replace "`r?`n", " ").Trim() } | Where-Object { $_ -ne "" }
$lines | Set-Content -LiteralPath $refs -Encoding UTF8

& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -refs $refs -out $features -mode citationfeatures | Out-Null
& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -refs $refs -out $records -mode citation | Out-Null
& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $alto -refs $refs -out $process -mode citationprocess | Out-Null

Push-Location $root
& cargo run -q -p grobid-cli --release -- citationfeatures --refs $refs --grobid-home $GrobidHome --compare $features
if ($LASTEXITCODE -ne 0) { Pop-Location; exit 1 }
& cargo run -q -p grobid-cli --release -- citation --refs $refs --grobid-home $GrobidHome --compare $records
if ($LASTEXITCODE -ne 0) { Pop-Location; exit 1 }
& cargo run -q -p grobid-cli --release -- citationprocess --refs $refs --grobid-home $GrobidHome --compare $process
$code = $LASTEXITCODE
Pop-Location

if ($code -eq 0) {
    Write-Host "PARITY OK  $base" -ForegroundColor Green
    if (-not $Keep) { Remove-Item -Recurse -Force $work }
    exit 0
}
Write-Host "DIVERGENCE  $base (artifacts in $work)" -ForegroundColor Red
exit 1
