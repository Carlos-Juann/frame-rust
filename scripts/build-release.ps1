param(
    [string]$Tag = "v1.0.0",
    [string]$TargetDir = "target",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$ver = ($Tag.TrimStart("v") -split "-")[0]

if (-not $SkipBuild) {
    cargo build --release --target-dir $TargetDir -p frame-ui -p frame-tools
    if ($LASTEXITCODE -ne 0) { throw "cargo release build failed" }
}

$stage = "dist\stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\bin" | Out-Null

Copy-Item "$TargetDir\release\frame-ui.exe" "$stage\frame-rust.exe"
Copy-Item "$TargetDir\release\frame-tools.exe" "$stage\bin\frame-tools.exe"
Copy-Item "LICENSE-MIT" "$stage\LICENSE-MIT"
Copy-Item "LICENSE-APACHE" "$stage\LICENSE-APACHE"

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
