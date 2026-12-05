param([string]$Pdf = "D:\Codebase\_ref\grobid\grobid-core\src\test\resources\test\0807.3577.pdf",
      [string]$Alto = "work\seg\arxiv.alto.xml", [switch]$Keep)
$ErrorActionPreference = "Stop"
$root = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1"
$java = Join-Path $root "runtime\bin\java.exe"
$onejar = Join-Path $root "grobid-core-0.9.1-onejar.jar"
$gh = Join-Path $root "grobid-home"
$out = "work\author.json"
& $java -cp "$PSScriptRoot\classes;$onejar" JavaOracle -gH $gh -pdf $Pdf -alto $Alto -out $out -mode author
if ($LASTEXITCODE -ne 0) { throw "oracle failed" }
$rootdir = "D:\Codebase\xDoc\grobid-rust"
Push-Location $rootdir
cargo run -q --release -p grobid-cli -- author --alto (Join-Path $rootdir "oracle\$Alto") --grobid-home $gh --compare (Join-Path $rootdir "oracle\$out")
$code = $LASTEXITCODE
Pop-Location
if (-not $Keep) { Remove-Item (Join-Path "work" "date.json") -ErrorAction SilentlyContinue }
if ($code -ne 0) { throw "parity failed" }
