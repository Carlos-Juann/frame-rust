param(
    [string]$Tag = "v1.0.0",
    [string]$TargetDir = "target",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$ver = ($Tag.TrimStart("v") -split "-")[0]

if (-not $SkipBuild) {
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    cargo build --release --target-dir $TargetDir -p frame-ui -p frame-tools
    if ($LASTEXITCODE -ne 0) { throw "cargo release build failed" }
}

$stage = "dist\stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\bin" | Out-Null

$mpvDll = "third_party\mpv\libmpv-2.dll"
if (-not (Test-Path $mpvDll)) {
    Write-Host "Fetching official LGPL-2.1 libmpv-2.dll from zhongfly/mpv-winbuild..."
    $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest" -Headers @{ "User-Agent" = "frame-rust-build" }
    $asset = $rel.assets | Where-Object { $_.name -match '^mpv-dev-lgpl-x86_64-\d+.*\.7z$' } | Select-Object -First 1
    if (-not $asset) { throw "Could not find LGPL x86_64 libmpv asset in zhongfly/mpv-winbuild latest release" }
    New-Item -ItemType Directory -Force -Path "third_party\mpv" | Out-Null
    $archive = "third_party\mpv\$($asset.name)"
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $archive
    tar -xf $archive -C "third_party\mpv" "libmpv-2.dll"
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $mpvDll)) {
        7z e $archive "libmpv-2.dll" -o"third_party\mpv" -y | Out-Null
    }
    if (-not (Test-Path $mpvDll)) { throw "Failed to extract libmpv-2.dll from $archive" }
    Remove-Item -Force $archive
}

Copy-Item "$TargetDir\release\frame-ui.exe" "$stage\frame-rust.exe"
Copy-Item "$TargetDir\release\frame-tools.exe" "$stage\bin\frame-tools.exe"
Copy-Item $mpvDll "$stage\bin\libmpv-2.dll"
Copy-Item "LICENSE-MIT" "$stage\LICENSE-MIT"
Copy-Item "LICENSE-APACHE" "$stage\LICENSE-APACHE"
Copy-Item "THIRD_PARTY_NOTICES.txt" "$stage\THIRD_PARTY_NOTICES.txt"

$env:PATH = "$env:USERPROFILE\.dotnet\tools;$env:PATH"
$msiOut = "dist\frame-rust-$Tag-win64-setup.msi"
$zipOut = "dist\frame-rust-$Tag-win64-portable.zip"
if (Test-Path $msiOut) { Remove-Item -Force $msiOut }
if (Test-Path $zipOut) { Remove-Item -Force $zipOut }

wix build "installer\frame-rust.wxs" `
    -ext WixToolset.UI.wixext `
    -ext WixToolset.Util.wixext `
    -d Version="$ver" `
    -d StageDir="$stage" `
    -d IconPath="crates\ui\assets\app.ico" `
    -arch x64 `
    -o "$msiOut"
if ($LASTEXITCODE -ne 0) { throw "wix build failed" }

Compress-Archive -Path "$stage\*" -DestinationPath "$zipOut" -Force

$hashes = @(
    "$((Get-FileHash $msiOut -Algorithm SHA256).Hash.ToLower())  $(Split-Path $msiOut -Leaf)",
    "$((Get-FileHash $zipOut -Algorithm SHA256).Hash.ToLower())  $(Split-Path $zipOut -Leaf)"
)
Set-Content -Path "dist\SHA256SUMS.txt" -Value $hashes -Encoding UTF8

Write-Host "Built release artifacts:"
Get-Item $msiOut, $zipOut, "dist\SHA256SUMS.txt" | Select-Object Name, Length
