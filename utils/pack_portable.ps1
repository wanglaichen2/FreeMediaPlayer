# 极简视频播放器免安装版：从 target/release 生成目录、ZIP 和 SHA256。
[CmdletBinding()]
param(
  [string]$Version = "",
  [string]$Product = "极简视频播放器"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$PackRoot = Join-Path $RepoRoot "Pack"
$StoreDir = Join-Path (Join-Path $RepoRoot "Store") $Product
$ProductPath = Join-Path $StoreDir "product.json"

$packageName = "FreeMediaPlayer"
$exeBase = "FreeMediaPlayer"
if (Test-Path -LiteralPath $ProductPath) {
  $meta = Get-Content -LiteralPath $ProductPath -Raw -Encoding UTF8 | ConvertFrom-Json
  if ($meta.packageName) { $packageName = [string]$meta.packageName }
  if ($meta.executableName) { $exeBase = [string]$meta.executableName }
}
$exeName = if ($exeBase.EndsWith(".exe")) { $exeBase } else { $exeBase + ".exe" }

if (-not $Version) {
  $cargo = Join-Path $RepoRoot "Cargo.toml"
  $line = Select-String -LiteralPath $cargo -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1
  if (-not $line) { throw "Cannot find package version in $cargo" }
  $Version = $line.Matches[0].Groups[1].Value
}
$parts = $Version.Trim().Split('.')
if ($parts.Count -gt 4) { throw "Invalid version: $Version" }
while ($parts.Count -lt 3) { $parts += "0" }
if ($parts.Count -eq 4) { $parts = $parts[0..2] }
$ThreeVer = $parts -join "."
if ($ThreeVer -notmatch '^\d+\.\d+\.\d+$') {
  throw "Version must be numeric, got: $Version"
}

$SourceDir = Join-Path $RepoRoot "target\release"
$ExePath = Join-Path $SourceDir $exeName
if (-not (Test-Path -LiteralPath $ExePath)) {
  throw "Missing $exeName in $SourceDir; run cargo build --release first."
}

$OutDir = Join-Path $PackRoot "Output\01_portable"
$ProductOutDir = Join-Path (Join-Path $PackRoot $Product) "Output"
$FolderName = $packageName + "_" + $ThreeVer + "_x64_Portable"
$DestDir = Join-Path $OutDir $FolderName
$ZipPath = Join-Path $OutDir ($FolderName + ".zip")
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
New-Item -ItemType Directory -Path $ProductOutDir -Force | Out-Null

Write-Host "[INFO] Product : $Product"
Write-Host "[INFO] Version : $ThreeVer"
Write-Host "[INFO] Source  : $SourceDir"
Write-Host "[1/3] Stage portable directory ..."
if (Test-Path -LiteralPath $DestDir) {
  Remove-Item -LiteralPath $DestDir -Recurse -Force
}
New-Item -ItemType Directory -Path $DestDir -Force | Out-Null
Copy-Item -LiteralPath $ExePath -Destination $DestDir -Force
# 解码库随包携带
$resourcesDir = Join-Path $RepoRoot "resources"
if (Test-Path -LiteralPath $resourcesDir) {
  Copy-Item -LiteralPath $resourcesDir -Destination $DestDir -Recurse -Force
}

Write-Host "[2/3] Create ZIP ..."
if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
Compress-Archive -Path (Join-Path $DestDir "*") -DestinationPath $ZipPath -Force

Write-Host "[3/3] Write SHA256 and sync product output ..."
$hash = Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256
$HashPath = $ZipPath + ".sha256.txt"
($hash.Hash + "  " + (Split-Path -Leaf $ZipPath)) |
  Set-Content -LiteralPath $HashPath -Encoding UTF8
Copy-Item -LiteralPath $ZipPath -Destination $ProductOutDir -Force
Copy-Item -LiteralPath $HashPath -Destination $ProductOutDir -Force

Write-Host ""
Write-Host "Portable directory: $DestDir"
Write-Host "Portable ZIP: $ZipPath"
Write-Host "Product copy: $(Join-Path $ProductOutDir (Split-Path -Leaf $ZipPath))"
exit 0
