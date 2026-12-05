# FundingAcknowledgementParser parity: 18-column features, labels, entities and
# annotation spans, Rust vs Java.
#
#   pwsh -File .\run-funding.ps1
#
# Uses the acknowledgement paragraphs from the upstream unit tests plus two
# synthetic funder/grant-number sentences.

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path -Parent $here
$GrobidHome = Join-Path $root "..\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
$GrobidHome = (Resolve-Path -LiteralPath $GrobidHome).Path
$Jar = Join-Path (Split-Path -Parent $GrobidHome) "grobid-core-0.9.1-onejar.jar"
$Java = Join-Path (Split-Path -Parent $GrobidHome) "runtime\bin\java.exe"
$Pdf = Join-Path $root "..\..\_ref\grobid\grobid-core\src\test\resources\test\0807.3577.pdf"
$Alto = Join-Path $here "work\seg\arxiv.alto.xml"

$work = Join-Path $here "work\funding"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$texts = Join-Path $work "fundings.txt"
$features = Join-Path $work "fundingfeatures.json"
$records = Join-Path $work "funding.json"

@(
    "Our warmest thanks to Patrice Lopez, the author of Grobid [22], DeLFT [20], and other open-source projects for his continuous support and inspiration with ideas, suggestions, and fruitful discussions. We thank Pedro Baptista de Castro for his support during this work. Special thanks to Erina Fujita for useful tips on the manuscript.",
    "This work was partly supported by MEXT Program: Data Creation and Utilization-Type Material Research and Development Project (Digital Transformation Initiative Center for Magnetic Materials) Grant Number [JPMXP1122715503].",
    "Christophe Castagne, Claudie Marec, Claudie Marec, Claudio Stalder,",
    "This work was supported by the National Science Foundation under grant number NSF-1234567 and by the European Research Council (ERC) grant ERC-2019-ADG-12345."
) | Set-Content -LiteralPath $texts -Encoding UTF8

& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $Alto -refs $texts -out $features -mode fundingfeatures | Out-Null
& $Java -cp "$here\classes;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $Alto -refs $texts -out $records -mode funding | Out-Null

Push-Location $root
& cargo run -q -p grobid-cli --release -- fundingfeatures --refs $texts --grobid-home $GrobidHome --compare $features
if ($LASTEXITCODE -ne 0) { Pop-Location; exit 1 }
& cargo run -q -p grobid-cli --release -- funding --refs $texts --grobid-home $GrobidHome --compare $records
$code = $LASTEXITCODE
Pop-Location

if ($code -eq 0) {
    Write-Host "PARITY OK  funding" -ForegroundColor Green
} else {
    Write-Host "DIVERGENCE  funding (artifacts in $work)" -ForegroundColor Red
}
exit $code
