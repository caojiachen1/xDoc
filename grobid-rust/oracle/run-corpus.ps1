# End-to-end corpus parity: every PDF in the GROBID test resources is run
# through Java GROBID and through `rustgrobid`, then both TEI documents are
# compared after whitespace normalisation.
#
#   pwsh -File .\run-corpus.ps1 [-PdfDir <dir>] [-GrobidHome <dir>] [-SkipJava]

param(
    [string]$PdfDir = "",
    [string]$GrobidHome = "",
    [switch]$SkipJava
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path -Parent $here

if (-not $GrobidHome) {
    $GrobidHome = Join-Path $root "..\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
}
$GrobidHome = (Resolve-Path -LiteralPath $GrobidHome).Path
$assets = Split-Path -Parent $GrobidHome
$Jar = Join-Path $assets "grobid-core-0.9.1-onejar.jar"
$Java = Join-Path $assets "runtime\bin\java.exe"
$pdfalto = Join-Path $GrobidHome "pdfalto\win-64\pdfalto\pdfalto.exe"

if (-not $PdfDir) {
    $PdfDir = Join-Path $root "..\..\_ref\grobid\grobid-core\src\test\resources\test"
}
$PdfDir = (Resolve-Path -LiteralPath $PdfDir).Path

$work = Join-Path $here "work\corpus"
$headerDir = Join-Path $here "work\headercorpus"
$fullteiDir = Join-Path $here "work\fulltei_alto"
$altoDir = Join-Path $work "alto"
New-Item -ItemType Directory -Force -Path $headerDir, $fullteiDir, $altoDir | Out-Null

$pdfs = Get-ChildItem -LiteralPath $PdfDir -Filter *.pdf | Sort-Object Name
if ($pdfs.Count -eq 0) {
    throw "no PDFs under $PdfDir"
}

if (-not $SkipJava -and (Get-ChildItem -LiteralPath $fullteiDir -Filter *.tei.xml | Measure-Object).Count -eq 0) {
    Write-Output "Java ALTO goldens are generated per document below."
}

$rows = @()
foreach ($pdf in $pdfs) {
    $base = [System.IO.Path]::GetFileNameWithoutExtension($pdf.Name)
    $alto = Join-Path $altoDir "$base.alto.xml"
    if (-not (Test-Path -LiteralPath $alto)) {
        Push-Location (Split-Path -Parent $pdfalto)
        & $pdfalto -q -blocks -noImage $pdf.FullName $alto | Out-Null
        Pop-Location
    }

    $headerJson = Join-Path $headerDir "$base.headertei.json"
    if (-not $SkipJava -and -not (Test-Path -LiteralPath $headerJson)) {
        & $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $pdf.FullName -alto $alto -out $headerJson -mode headertei | Out-Null
    }

    $headerResult = "skip"
    if (Test-Path -LiteralPath $headerJson) {
        $line = (& cargo run -q --release -p grobid-cli -- processheader --alto $alto --grobid-home $GrobidHome --compare $headerJson 2>&1 | Select-String "tei:" | Select-Object -Last 1).ToString()
        $headerResult = if ($line -match "matching=1") { "OK" } else { "DIFF" }
    }

    $fulltextResult = "skip"
    $javaTei = Join-Path $fullteiDir "$base.tei.xml"
    if (-not $SkipJava -and -not (Test-Path -LiteralPath $javaTei)) {
        & $Java -cp "$here\classes;$here\src;$Jar" JavaOracle -gH $GrobidHome -pdf $pdf.FullName -alto $alto -out $javaTei -mode fullteitei | Out-Null
    }
    if (Test-Path -LiteralPath $javaTei) {
        $line = (& cargo run -q --release -p grobid-cli -- processfulltext --alto $alto --grobid-home $GrobidHome --compare $javaTei 2>&1 | Select-String "tei:" | Select-Object -Last 1).ToString()
        $fulltextResult = if ($line -match "equal=true") { "OK" } else { "DIFF" }
    }

    $rows += [pscustomobject]@{ Pdf = $base; Header = $headerResult; Fulltext = $fulltextResult }
}

$rows | Format-Table -AutoSize
$headerOk = ($rows | Where-Object Header -eq "OK").Count
$fulltextOk = ($rows | Where-Object Fulltext -eq "OK").Count
Write-Output "header: $headerOk/$($rows.Count) fulltext: $fulltextOk/$($rows.Count)"

$bad = @($rows | Where-Object { $_.Header -eq "DIFF" -or $_.Fulltext -eq "DIFF" })
if ($bad.Count -gt 0) {
    Write-Output "non-matching documents: $($bad.Count)"
    exit 1
}
