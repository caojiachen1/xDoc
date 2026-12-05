param([string]$Pdf = "D:\Codebase\_ref\grobid\grobid-core\src\test\resources\test\0807.3577.pdf",
      [string]$Alto = "work\seg\arxiv.alto.xml", [switch]$Keep)
$ErrorActionPreference = "Stop"
$root = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1"
$java = Join-Path $root "runtime\bin\java.exe"
$onejar = Join-Path $root "grobid-core-0.9.1-onejar.jar"
$gh = Join-Path $root "grobid-home"
$out = "work\textutils.json"
& $java -cp "$PSScriptRoot\classes;$onejar" JavaOracle -gH $gh -pdf $Pdf -alto $Alto -out $out -mode textutils
if ($LASTEXITCODE -ne 0) { throw "oracle failed" }
Set-Location "D:\Codebase\xDoc\grobid-rust"
cargo run -q --release -p grobid-cli -- textutils --alto (Join-Path "oracle" $Alto) --compare (Join-Path "oracle" $out)
if ($LASTEXITCODE -ne 0) { throw "parity failed" }
if (-not $Keep) { Remove-Item (Join-Path "oracle" $out) -ErrorAction SilentlyContinue }
