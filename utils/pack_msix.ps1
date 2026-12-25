# 极简视频播放器 MSIX：从 target/release 打包，默认不签名（商店提交由微软重签）。
# 默认证书仅供本地侧载测试；商店身份由 Store/<商品名> 配置提供。
[CmdletBinding()]
param(
  [string]$Version = "",
  [string]$Product = "",
  [string]$ProductFile = "",
  [ValidateSet("auto", "yes", "no")][string]$SignMode = "auto",
  [string]$PfxPath = "",
  [string]$PfxPassword = ""
)

$ErrorActionPreference = "Stop"
$UtilsRoot = $PSScriptRoot
$RepoRoot = Split-Path -Parent $UtilsRoot
$PackRoot = Join-Path $RepoRoot "Pack"
$StoreRoot = Join-Path $RepoRoot "Store"
$TemplateRoot = Join-Path $UtilsRoot "msix"

function Read-JsonFile {
  param([Parameter(Mandatory = $true)][string]$Path)
  return Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
}

function Find-KitTool {
  param([Parameter(Mandatory = $true)][string]$ToolName)

  $kitBin = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
  if (Test-Path -LiteralPath $kitBin) {
    $versions = Get-ChildItem -LiteralPath $kitBin -Directory -ErrorAction SilentlyContinue |
      Sort-Object Name -Descending
    foreach ($ver in $versions) {
      foreach ($arch in @("x64", "x86")) {
        $candidate = Join-Path $ver.FullName (Join-Path $arch $ToolName)
        if (Test-Path -LiteralPath $candidate) { return $candidate }
      }
    }
  }
  $cmd = Get-Command $ToolName -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  return ""
}

function Normalize-Version {
  param([string]$Value)
  if (-not $Value) {
    $cargo = Join-Path $RepoRoot "Cargo.toml"
    $line = Select-String -LiteralPath $cargo -Pattern '^version\s*=\s*"([^"]+)"' |
      Select-Object -First 1
    if (-not $line) { throw "Cannot find package version in $cargo" }
    $Value = $line.Matches[0].Groups[1].Value
  }
  $parts = $Value.Trim().Split('.')
  if ($parts.Count -gt 4) { throw "MSIX version must have at most four parts: $Value" }
  while ($parts.Count -lt 4) { $parts += "0" }
  $Value = $parts -join "."
  if ($Value -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "MSIX version must be numeric four-part, got: $Value"
  }
  return $Value
}

if (-not $Product -and $ProductFile) {
  $raw = Get-Content -LiteralPath $ProductFile -Raw -Encoding UTF8
  $Product = ($raw -split "`r?`n")[0].Trim()
}
if (-not $Product) { $Product = "极简视频播放器" }

$StoreDir = Join-Path $StoreRoot $Product
$IdentityPath = Join-Path $StoreDir "identity.json"
# 正式商店身份放 identity.local.json（已 git 忽略）；存在则优先使用，仓库里只留占位 identity.json
$LocalIdentityPath = Join-Path $StoreDir "identity.local.json"
if (Test-Path -LiteralPath $LocalIdentityPath) {
  $IdentityPath = $LocalIdentityPath
  Write-Host "[INFO] Identity source: local override (identity.local.json, git-ignored)"
}
$ProductPath = Join-Path $StoreDir "product.json"
if (-not (Test-Path -LiteralPath $IdentityPath)) {
  throw "Missing Store\$Product\identity.json"
}
$identity = Read-JsonFile $IdentityPath
$meta = $null
if (Test-Path -LiteralPath $ProductPath) { $meta = Read-JsonFile $ProductPath }

$packageName = "FreeMediaPlayer"
$exeBase = "FreeMediaPlayer"
$appId = "FreeMediaPlayer"
$displayName = "极简视频播放器"
$description = "极简本地视频与图片播放器"
if ($meta) {
  if ($meta.packageName) { $packageName = [string]$meta.packageName }
  if ($meta.executableName) { $exeBase = [string]$meta.executableName }
  if ($meta.appId) { $appId = [string]$meta.appId }
  if ($meta.displayName) { $displayName = [string]$meta.displayName }
  if ($meta.description) { $description = [string]$meta.description }
}
$exeName = if ($exeBase.EndsWith(".exe")) { $exeBase } else { $exeBase + ".exe" }
$Version = Normalize-Version $Version

# 商店身份自检：PFN 必须由 Identity.Name 加下划线后缀组成
if ($identity.packageFamilyName -and
    -not ([string]$identity.packageFamilyName).StartsWith([string]$identity.identityName + "_")) {
  throw "identity.json 的 packageFamilyName 与 identityName 不匹配，请核对 Partner Center 身份。"
}
if ([string]$identity.identityName -match 'PENDING') {
  Write-Warning "identity.json 仍是占位身份（$($identity.identityName)）：上传商店前请替换为 Partner Center 中「$Product」的真实标识。"
}
# 微软商店要求主版本号不能为 0、第四段必须为 0
$versionParts = $Version.Split('.')
if ($versionParts[0] -eq "0") {
  Write-Warning "包版本 $Version 的主版本号为 0：微软商店要求主版本号不能为 0，提交可能被拒（本地侧载不受影响）。"
}
if ($versionParts[3] -ne "0") {
  throw "商店包版本第四段必须为 0（当前 $Version）"
}

# zh-CN 文案覆盖默认值；DisplayName 必须与 Partner Center 预留名称一致。
$namesPath = Join-Path $StoreDir "localized_names.json"
if (Test-Path -LiteralPath $namesPath) {
  $names = Read-JsonFile $namesPath
  if ($names.languages.'zh-CN'.displayName) {
    $displayName = [string]$names.languages.'zh-CN'.displayName
  }
  if ($names.languages.'zh-CN'.description) {
    $description = [string]$names.languages.'zh-CN'.description
  }
}

$SourceDir = Join-Path $RepoRoot "target\release"
$ExePath = Join-Path $SourceDir $exeName
if (-not (Test-Path -LiteralPath $ExePath)) {
  throw "Missing $exeName in $SourceDir; run cargo build --release first."
}
$OutDir = Join-Path (Join-Path $PackRoot $Product) "Output"
$Layout = Join-Path $PackRoot ("msix_layout_" + $Product)
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

Write-Host "[INFO] Product    : $Product"
Write-Host "[INFO] Version    : $Version"
Write-Host "[INFO] Source     : $SourceDir"
Write-Host "[INFO] Output     : $OutDir"

Write-Host "[1/5] Build MSIX layout ..."
if (Test-Path -LiteralPath $Layout) {
  Remove-Item -LiteralPath $Layout -Recurse -Force
}
New-Item -ItemType Directory -Path $Layout -Force | Out-Null
Copy-Item -LiteralPath $ExePath -Destination $Layout -Force
# 随包携带解码库：resources\libmpv-2.dll（播放器按 exe 同级的 resources 目录查找）
$resourcesDir = Join-Path $RepoRoot "resources"
if (Test-Path -LiteralPath $resourcesDir) {
  Copy-Item -LiteralPath $resourcesDir -Destination $Layout -Recurse -Force
}

$AssetsDir = Join-Path $Layout "Assets"
$ProductAssets = Join-Path $StoreDir "Assets"
$BrandAssets = Join-Path $StoreRoot "Assets"
if ((Test-Path -LiteralPath $ProductAssets) -and
    (Get-ChildItem -LiteralPath $ProductAssets -File -ErrorAction SilentlyContinue)) {
  New-Item -ItemType Directory -Path $AssetsDir -Force | Out-Null
  Copy-Item -Path (Join-Path $ProductAssets "*") -Destination $AssetsDir -Force
  Write-Host "      using Store/$Product/Assets"
} elseif ((Test-Path -LiteralPath $BrandAssets) -and
    (Get-ChildItem -LiteralPath $BrandAssets -File -ErrorAction SilentlyContinue)) {
  New-Item -ItemType Directory -Path $AssetsDir -Force | Out-Null
  Copy-Item -Path (Join-Path $BrandAssets "*") -Destination $AssetsDir -Force
  Write-Host "      using Store/Assets"
} else {
  & (Join-Path $TemplateRoot "ensure_assets.ps1") `
    -AssetsDir $AssetsDir `
    -IcoPath (Join-Path $RepoRoot "icons\icon.ico") `
    -FallbackExe $ExePath
}

$ManifestTemplate = Join-Path $StoreDir "AppxManifest.xml"
if (-not (Test-Path -LiteralPath $ManifestTemplate)) {
  $ManifestTemplate = Join-Path $TemplateRoot "AppxManifest.xml"
}
$ManifestPath = Join-Path $Layout "AppxManifest.xml"
Copy-Item -LiteralPath $ManifestTemplate -Destination $ManifestPath -Force

Write-Host "[2/5] Stamp identity, application and version ..."
[xml]$xml = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8
$xml.Package.Identity.Name = [string]$identity.identityName
$xml.Package.Identity.Publisher = [string]$identity.publisher
$xml.Package.Identity.Version = $Version
$xml.Package.Properties.DisplayName = $displayName
$xml.Package.Properties.PublisherDisplayName = [string]$identity.publisherDisplayName
$xml.Package.Properties.Description = $description
$app = $xml.Package.Applications.Application
$app.Executable = $exeName
$app.Id = $appId
$nsMgr = New-Object System.Xml.XmlNamespaceManager($xml.NameTable)
$nsMgr.AddNamespace("uap", "http://schemas.microsoft.com/appx/manifest/uap/windows10")
$visual = $xml.SelectSingleNode("//uap:VisualElements", $nsMgr)
if ($visual) {
  $visual.SetAttribute("DisplayName", $displayName)
  $visual.SetAttribute("Description", $description)
}
$tile = $xml.SelectSingleNode("//uap:DefaultTile", $nsMgr)
if ($tile) { $tile.SetAttribute("ShortName", $displayName) }
$utf8NoBom = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText($ManifestPath, $xml.OuterXml, $utf8NoBom)

Write-Host "[3/5] Find MakeAppx / SignTool ..."
$makeAppx = Find-KitTool "MakeAppx.exe"
$signTool = Find-KitTool "SignTool.exe"
if (-not $makeAppx) { throw "MakeAppx.exe not found. Install the Windows SDK." }
if (-not $signTool) { throw "SignTool.exe not found. Install the Windows SDK." }
Write-Host "      MAKEAPPX=$makeAppx"
Write-Host "      SIGNTOOL=$signTool"

$msixName = $packageName + "_" + $Version + "_x64.msix"
$msix = Join-Path $OutDir $msixName
if (Test-Path -LiteralPath $msix) { Remove-Item -LiteralPath $msix -Force }

Write-Host "[4/5] MakeAppx pack ..."
try {
  & $makeAppx pack /d $Layout /p $msix /o
  if ($LASTEXITCODE -ne 0) { throw "MakeAppx failed with exit code $LASTEXITCODE." }
} finally {
  Remove-Item -LiteralPath $Layout -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "[5/5] Sign MSIX ..."
$usePfx = $PfxPath
if (-not $usePfx) { $usePfx = $env:MSIX_PFX }
$usePwd = $PfxPassword
if (-not $usePwd) { $usePwd = $env:MSIX_PFX_PASSWORD }
if (-not $usePwd) { $usePwd = $env:MSIX_SIGN_PFX_PASSWORD }
$tempPfx = ""

# CI 可直接传入 base64 PFX，私钥只写入临时文件并在签名后删除。
if (-not $usePfx -and $env:MSIX_SIGN_PFX_BASE64) {
  $tempPfx = Join-Path $env:TEMP ("FreeMediaPlayer_MSIX_" + [Guid]::NewGuid().ToString("N") + ".pfx")
  [System.IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($env:MSIX_SIGN_PFX_BASE64))
  $usePfx = $tempPfx
}

# 提交商店的包由微软重新签名，不需要本地签名；Partner Center 身份（形如 7395C427.xxx）默认跳过签名
$effectiveSign = $SignMode
if ($effectiveSign -eq "auto") {
  if ($usePfx) { $effectiveSign = "yes" }
  elseif ([string]$identity.identityName -match '^[0-9A-Za-z]+\.[A-Za-z0-9]+$') { $effectiveSign = "no" }
  else { $effectiveSign = "yes" }
}
$signed = $false

try {
  if ($effectiveSign -eq "no") {
    if ($usePfx) { Write-Warning "已指定 --no-sign，忽略提供的 PFX" }
    Write-Host "      Skip signing (Store re-signs uploaded packages)"
  } else {
    if ($usePfx) {
      if (-not (Test-Path -LiteralPath $usePfx)) { throw "PFX not found: $usePfx" }
      $pfx = $usePfx
      $pfxPass = $usePwd
      Write-Host "      Using provided PFX"
    } else {
      $signingDir = Join-Path $PackRoot "Signing"
      New-Item -ItemType Directory -Path $signingDir -Force | Out-Null
      $pfx = Join-Path $signingDir ($packageName + "_Test.pfx")
      $pfxPass = "FreeMediaPlayerLocalTest"
      if (Test-Path -LiteralPath $pfx) { Remove-Item -LiteralPath $pfx -Force }
      & (Join-Path $TemplateRoot "make_test_pfx.ps1") `
        -OutPfx $pfx `
        -Password $pfxPass `
        -IdentityJson $IdentityPath
      Write-Host "      Using local self-signed test certificate (sideload only)"
    }

    $signArgs = @("sign", "/fd", "SHA256", "/a", "/f", $pfx)
    if ($pfxPass) { $signArgs += @("/p", $pfxPass) }
    $signArgs += $msix
    & $signTool @signArgs
    if ($LASTEXITCODE -ne 0) { throw "SignTool failed with exit code $LASTEXITCODE." }
    $signed = $true
  }
} finally {
  if ($tempPfx) { Remove-Item -LiteralPath $tempPfx -Force -ErrorAction SilentlyContinue }
}

$hash = Get-FileHash -LiteralPath $msix -Algorithm SHA256
($hash.Hash + "  " + (Split-Path -Leaf $msix)) |
  Set-Content -LiteralPath ($msix + ".sha256.txt") -Encoding UTF8

$metaOut = Join-Path $OutDir "store_identity.txt"
$signingText = if ($signed) { "Local self-signed certificate (sideload only)" } else { "Unsigned (Microsoft Store re-signs on submission)" }
@(
  "Product=$Product"
  "DisplayName=$displayName"
  "Identity.Name=$($identity.identityName)"
  "Identity.Publisher=$($identity.publisher)"
  "PublisherDisplayName=$($identity.publisherDisplayName)"
  "PackageFamilyName=$($identity.packageFamilyName)"
  "PackageSid=$($identity.packageSid)"
  "StoreId=$($identity.storeId)"
  "Version=$Version"
  "Msix=$msix"
  "Signing=$signingText"
) | Set-Content -LiteralPath $metaOut -Encoding UTF8

Write-Host ""
Write-Host "MSIX OK: $msix"
Write-Host "Identity: $($identity.identityName) / $($identity.publisher)"
if ($signed) {
  Write-Host "Signed with local self-signed certificate (sideload test only)"
  Write-Host "Sideload: Add-AppxPackage -Path `"$msix`""
  Write-Host "Store upload: rerun without --sign, Microsoft re-signs unsigned packages"
} else {
  Write-Host "Store upload: $msix (Microsoft re-signs on submission)"
  Write-Host "Sideload test: rerun with --sign to get a self-signed package"
}
exit 0
