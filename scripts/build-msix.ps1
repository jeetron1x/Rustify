param(
    [string]$Version = "0.1.0.0",
    [string]$IdentityName = "",
    [string]$Publisher = "",
    [string]$PublisherDisplayName = "",
    [string]$TargetDir = "target",
    [switch]$AllowPlaceholders
)

$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)

if ($Version -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "MSIX Version must be 4-part (e.g. 0.1.0.0), got '$Version'."
}

$hasPlaceholders = [string]::IsNullOrWhiteSpace($IdentityName) `
    -or [string]::IsNullOrWhiteSpace($Publisher) `
    -or [string]::IsNullOrWhiteSpace($PublisherDisplayName)

if ($hasPlaceholders -and -not $AllowPlaceholders) {
    throw "Provide -IdentityName, -Publisher, and -PublisherDisplayName from Microsoft Partner Center (or pass -AllowPlaceholders for a dry-run staging folder)."
}

$exePath = Join-Path $TargetDir "release\rustify.exe"
$workerPath = Join-Path $TargetDir "release\rustify-tools.exe"
$mpvPath = "third_party\mpv\libmpv-2.dll"

foreach ($req in @($exePath, $workerPath, $mpvPath)) {
    if (-not (Test-Path $req)) {
        throw "Required build artifact missing: $req"
    }
}

$stage = "dist\msix-stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\bin", "$stage\Assets" | Out-Null

# Copy executables, runtime DLLs, and required license notices.
Copy-Item $exePath "$stage\rustify.exe"
Copy-Item $workerPath "$stage\bin\rustify-tools.exe"
Copy-Item $mpvPath "$stage\bin\libmpv-2.dll"

$loader = Get-ChildItem "$TargetDir\release\build\webview2-com-sys" -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Name -eq "x64" } | Select-Object -First 1
if (-not $loader -and (Test-Path "$TargetDir\release\WebView2Loader.dll")) {
    $loader = Get-Item "$TargetDir\release\WebView2Loader.dll"
}
if ($loader) {
    Copy-Item $loader.FullName "$stage\WebView2Loader.dll"
    Copy-Item $loader.FullName "$stage\bin\WebView2Loader.dll"
}

foreach ($doc in @("LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES.txt", "NOTICE.md", "PRIVACY.md", "README.md")) {
    if (Test-Path $doc) { Copy-Item $doc "$stage\$doc" }
}

# Generate Microsoft Store visual assets from crates/ui/assets/logo.png with dark logo-matched background.
Add-Type -AssemblyName System.Drawing
$logoImg = [System.Drawing.Image]::FromFile((Resolve-Path "crates\ui\assets\logo.png").Path)
$bgColor = [System.Drawing.Color]::FromArgb(255, 22, 20, 18) # #161412

function Save-TileAsset([string]$Name, [int]$W, [int]$H, [double]$LogoScale, [bool]$OpaqueBg) {
    $bmp = New-Object System.Drawing.Bitmap($W, $H, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    if ($OpaqueBg) { $g.Clear($bgColor) } else { $g.Clear([System.Drawing.Color]::Transparent) }
    $side = [int]([Math]::Min($W, $H) * $LogoScale)
    $x = [int](($W - $side) / 2)
    $y = [int](($H - $side) / 2)
    $g.DrawImage($logoImg, $x, $y, $side, $side)
    $g.Dispose()
    $out = Join-Path "$stage\Assets" $Name
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

try {
    Save-TileAsset "StoreLogo.png"          50  50  0.86 $false
    Save-TileAsset "Square44x44Logo.png"    44  44  0.86 $false
    Save-TileAsset "Square150x150Logo.png" 150 150  0.68 $true
    Save-TileAsset "Wide310x150Logo.png"   310 150  0.68 $true
    Save-TileAsset "Square310x310Logo.png" 310 310  0.64 $true
    Save-TileAsset "SplashScreen.png"      620 300  0.56 $true
} finally {
    $logoImg.Dispose()
}

# Render AppxManifest.xml into staging directory.
$manifest = Get-Content "installer\AppxManifest.xml" -Raw -Encoding UTF8
$manifest = $manifest -replace 'Version="\d+\.\d+\.\d+\.\d+"', "Version=`"$Version`""
if (-not [string]::IsNullOrWhiteSpace($IdentityName)) {
    $manifest = $manifest -replace 'YOUR_PARTNER_CENTER_IDENTITY_NAME', $IdentityName
}
if (-not [string]::IsNullOrWhiteSpace($Publisher)) {
    $manifest = $manifest -replace 'CN=YOUR_PARTNER_CENTER_PUBLISHER_ID', $Publisher
}
if (-not [string]::IsNullOrWhiteSpace($PublisherDisplayName)) {
    $manifest = $manifest -replace 'YOUR_PUBLISHER_DISPLAY_NAME', $PublisherDisplayName
}
Set-Content -Path "$stage\AppxManifest.xml" -Value $manifest -Encoding UTF8

Write-Host "Prepared MSIX staging folder at $stage"

if ($hasPlaceholders) {
    Write-Host "Dry-run complete (placeholders kept). Supply Partner Center values to build an uploadable .msix."
    exit 0
}

$makeappx = (Get-Command makeappx.exe -ErrorAction SilentlyContinue).Source
if (-not $makeappx) {
    $found = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "makeappx.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if ($found) { $makeappx = $found.FullName }
}

if (-not $makeappx) {
    Write-Warning "makeappx.exe not found. Install the Windows 10/11 SDK (winget install Microsoft.WindowsSDK.10.0.26100) and re-run this script to pack dist\rustify-$Version-x64.msix."
    exit 0
}

$msixOut = "dist\rustify-$Version-x64.msix"
if (Test-Path $msixOut) { Remove-Item -Force $msixOut }
& $makeappx pack /d (Resolve-Path $stage).Path /p $msixOut /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE" }
Write-Host "Built MSIX package: $msixOut"
