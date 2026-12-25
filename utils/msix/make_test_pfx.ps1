param(
  [Parameter(Mandatory = $true)][string]$OutPfx,
  [Parameter(Mandatory = $true)][string]$Password,
  [Parameter(Mandatory = $false)][string]$IdentityJson = ""
)

$ErrorActionPreference = "Stop"
if (-not $IdentityJson) {
  $IdentityJson = Join-Path $PSScriptRoot "identity.json"
}
$identity = Get-Content -LiteralPath $IdentityJson -Raw -Encoding UTF8 | ConvertFrom-Json
$subject = [string]$identity.publisher
if (-not $subject) {
  throw "identity.json has no publisher value."
}

$outDir = Split-Path -Parent $OutPfx
if ($outDir) { New-Item -ItemType Directory -Path $outDir -Force | Out-Null }
$secure = ConvertTo-SecureString -String $Password -AsPlainText -Force
$cert = New-SelfSignedCertificate -Type Custom `
  -Subject $subject `
  -KeyUsage DigitalSignature `
  -FriendlyName "TagStudio MSIX Local Test" `
  -CertStoreLocation "Cert:\CurrentUser\My" `
  -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
try {
  Export-PfxCertificate -Cert $cert -FilePath $OutPfx -Password $secure | Out-Null
  $cerPath = [System.IO.Path]::ChangeExtension($OutPfx, ".cer")
  Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
  Write-Host "Created local test certificate: $OutPfx"
  Write-Host "Sideload certificate: $cerPath"
} finally {
  Remove-Item -Path ("Cert:\CurrentUser\My\" + $cert.Thumbprint) -Force -ErrorAction SilentlyContinue
}
