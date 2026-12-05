<#
.SYNOPSIS
    Differential oracle run: pdfalto -> Java GROBID -> rustgrobid, then diff.

.DESCRIPTION
    The whole point of this script is that Java and Rust read the *same* ALTO
    file. pdfalto is the shared C++ front end; everything after it is the part
    being ported, so any divergence is attributable to Rust code and not to the
    PDF parser.

    Exits non-zero unless all three lanes match exactly:
      tokens   - text, geometry, font of every token in the parsed blocks
      features - all 32 columns of the header feature vector
      labels   - the Wapiti header label sequence

.EXAMPLE
    ./run-oracle.ps1
    ./run-oracle.ps1 -Pdf ../../_ref/grobid/grobid-core/src/test/resources/org/grobid/core/engines/sample1/sample.pdf
#>
[CmdletBinding()]
param(
    [string] $Pdf,
    [string] $GrobidHome = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home",
    [string] $Java = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\runtime\bin\java.exe",
    [string] $Jar = "D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-core-0.9.1-onejar.jar",
    [int] $Blocks = 3,
    [switch] $Keep
)

$ErrorActionPreference = 'Stop'
$oracleDir = $PSScriptRoot
$repoDir = Split-Path $oracleDir -Parent
$workDir = Join-Path $oracleDir 'work'
$classesDir = Join-Path $oracleDir 'classes'

if (-not $Pdf) {
    $Pdf = "D:\Codebase\_ref\grobid\grobid-core\src\test\resources\org\grobid\core\engines\samplePdf.segmentation.pdf"
}
foreach ($required in @($Pdf, $GrobidHome, $Java, $Jar)) {
    if (-not (Test-Path $required)) { throw "missing: $required" }
}
if (-not (Test-Path $workDir)) { New-Item -ItemType Directory -Path $workDir | Out-Null }

$stem = [System.IO.Path]::GetFileNameWithoutExtension($Pdf)
$altoPath = Join-Path $workDir "$stem.alto.xml"
$oraclePath = Join-Path $workDir "$stem.oracle.json"
$rustPath = Join-Path $workDir "$stem.rust.json"

# 1. shared front end
$pdfalto = Join-Path $GrobidHome 'pdfalto\win-64\pdfalto\pdfalto.exe'
Push-Location (Split-Path $pdfalto -Parent)
try {
    & $pdfalto -q -blocks -noImage $Pdf $altoPath
    if ($LASTEXITCODE -ne 0) { throw "pdfalto failed ($LASTEXITCODE)" }
} finally { Pop-Location }
Write-Host ("alto      {0} ({1} bytes)" -f $altoPath, (Get-Item $altoPath).Length)

# 2. Java side
$javac = (Get-Command javac -ErrorAction SilentlyContinue)?.Source
$sources = @(
    (Join-Path $oracleDir 'JavaOracle.java'),
    (Join-Path $oracleDir 'src\org\grobid\core\document\AltoDocumentFactory.java')
)
$needsCompile = -not (Test-Path (Join-Path $classesDir 'JavaOracle.class'))
if (-not $needsCompile) {
    $classTime = (Get-Item (Join-Path $classesDir 'JavaOracle.class')).LastWriteTime
    foreach ($source in $sources) {
        if ((Get-Item $source).LastWriteTime -gt $classTime) { $needsCompile = $true }
    }
}
if ($needsCompile) {
    if (-not $javac) { throw "javac not on PATH and $classesDir is stale" }
    Push-Location $oracleDir
    try { & $javac -nowarn -cp $Jar -d $classesDir @sources }
    finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw "javac failed ($LASTEXITCODE)" }
}

& $Java -Xmx2g -cp "$classesDir;$Jar" JavaOracle -gH $GrobidHome -pdf $Pdf -alto $altoPath -out $oraclePath -blocks $Blocks 2>&1 |
    Where-Object { $_ -notmatch 'WARNING|SLF4J|^\s*$' } |
    ForEach-Object { Write-Host "java      $_" }
if ($LASTEXITCODE -ne 0) { throw "JavaOracle failed ($LASTEXITCODE)" }

# 3. Rust side, diffing against the Java dump
Push-Location $repoDir
try {
    $model = Join-Path $GrobidHome 'models\header\model.wapiti'
    & cargo run -q -p grobid-cli --release -- header --alto $altoPath --pieces $oraclePath --grobid-home $GrobidHome --model $model --compare $oraclePath --out $rustPath 2>&1 |
        Where-Object { $_ -notmatch '^warning|^\s+-->|^\s+\||^\s+=|^\s*$' } |
        ForEach-Object { Write-Host "rust      $_" }
} finally { Pop-Location }

$rust = Get-Content $rustPath -Raw | ConvertFrom-Json
$tokenDiff = $rust.tokenDiff
$featureDiff = $rust.diff
$labelDiff = $rust.labelDiff
$ok = ($tokenDiff.matching -eq $tokenDiff.tokens) -and
      ($featureDiff.matching -eq $featureDiff.rows) -and
      ($labelDiff.matching -eq $labelDiff.rows)

Write-Host ""
Write-Host ("tokens    {0}/{1}" -f $tokenDiff.matching, $tokenDiff.tokens)
Write-Host ("features  {0}/{1} rows" -f $featureDiff.matching, $featureDiff.rows)
Write-Host ("labels    {0}/{1}" -f $labelDiff.matching, $labelDiff.rows)

if (-not $Keep) {
    Remove-Item $altoPath, $oraclePath, $rustPath -ErrorAction SilentlyContinue
}

if ($ok) { Write-Host "PARITY OK" -ForegroundColor Green; exit 0 }
Write-Host "DIVERGENCE" -ForegroundColor Red
exit 1
