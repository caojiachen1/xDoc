param([string]$Pdf = "D:\Codebase\_ref\grobid\grobid-core\src\test\resources\test\0807.3577.pdf",
      [string]$Alto = "work\seg\arxiv.alto.xml", [switch]$Keep)
$ErrorActionPreference = "Stop"
$root = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1"
$java = Join-Path $root "runtime\bin\java.exe"
$onejar = Join-Path $root "grobid-core-0.9.1-onejar.jar"
$gh = Join-Path $root "grobid-home"
$rootdir = "D:\Codebase\xDoc\grobid-rust"

foreach ($mode in @("affiliationfeatures", "affiliation")) {
    $out = "work\affiliation-$mode.json"
    & $java -cp "$PSScriptRoot\classes;$onejar" JavaOracle -gH $gh -pdf $Pdf -alto $Alto -out $out -mode $mode
    if ($LASTEXITCODE -ne 0) { throw "oracle failed ($mode)" }
    Push-Location $rootdir
    cargo run -q --release -p grobid-cli -- $mode --alto (Join-Path $rootdir "oracle\$Alto") --grobid-home $gh --compare (Join-Path $rootdir "oracle\$out")
    $code = $LASTEXITCODE
    Pop-Location
    if ($code -ne 0) { throw "parity failed ($mode)" }
    if (-not $Keep) { Remove-Item (Join-Path "work" "affiliation-$mode.json") -ErrorAction SilentlyContinue }
}

