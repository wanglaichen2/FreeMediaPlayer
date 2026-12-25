# 从 TagStudio 图标生成 MSIX 所需的 PNG 资源。
param(
  [Parameter(Mandatory = $true)][string]$AssetsDir,
  [Parameter(Mandatory = $true)][string]$IcoPath,
  [string]$FallbackExe = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Path $AssetsDir -Force | Out-Null

function Get-SourceBitmap {
  param([string]$Ico, [string]$Exe)

  if ($Ico -and (Test-Path -LiteralPath $Ico)) {
    try {
      $fs = [System.IO.File]::OpenRead($Ico)
      try {
        $icon = New-Object System.Drawing.Icon $fs
        $bmp = $icon.ToBitmap()
        $icon.Dispose()
        return $bmp
      } finally {
        $fs.Dispose()
      }
    } catch {
      Write-Host "  [WARN] load ico failed: $($_.Exception.Message)"
    }
  }

  if ($Exe -and (Test-Path -LiteralPath $Exe)) {
    $icon = [System.Drawing.Icon]::ExtractAssociatedIcon($Exe)
    if ($icon) {
      $bmp = $icon.ToBitmap()
      $icon.Dispose()
      return $bmp
    }
  }

  throw "No usable icon found: $Ico"
}

function Save-ResizedPng {
  param(
    [System.Drawing.Bitmap]$Source,
    [int]$Width,
    [int]$Height,
    [string]$Path
  )
  $bmp = New-Object System.Drawing.Bitmap $Width, $Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.Clear([System.Drawing.Color]::Transparent)
  $scale = [Math]::Min($Width / [double]$Source.Width, $Height / [double]$Source.Height)
  $dw = [int]($Source.Width * $scale)
  $dh = [int]($Source.Height * $scale)
  $dx = [int](($Width - $dw) / 2)
  $dy = [int](($Height - $dh) / 2)
  $g.DrawImage($Source, $dx, $dy, $dw, $dh)
  $g.Dispose()
  $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
}

$baseBmp = Get-SourceBitmap -Ico $IcoPath -Exe $FallbackExe
$targets = [ordered]@{
  "StoreLogo.png"         = @(50, 50)
  "Square44x44Logo.png"   = @(44, 44)
  "Square150x150Logo.png" = @(150, 150)
  "Square310x310Logo.png" = @(310, 310)
  "Wide310x150Logo.png"   = @(310, 150)
  "SplashScreen.png"      = @(620, 300)
}
foreach ($name in $targets.Keys) {
  $size = $targets[$name]
  $out = Join-Path $AssetsDir $name
  Save-ResizedPng -Source $baseBmp -Width $size[0] -Height $size[1] -Path $out
  Write-Host "  asset: $name ($($size[0])x$($size[1]))"
}
$baseBmp.Dispose()
