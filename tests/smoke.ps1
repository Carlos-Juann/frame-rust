# Starts the release build with a one-file playlist and reports whether it stays up and what it uses.
param([string]$Exe = "target/release/frame-rust-lite.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

$dir = Join-Path $env:RUNNER_TEMP "smoke"
New-Item -ItemType Directory -Force -Path $dir, smoke-out | Out-Null
Copy-Item $Exe $dir

$png = Join-Path $dir "red.png"
$bmp = New-Object System.Drawing.Bitmap 800, 600
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::Red)
$bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)

$mp4 = Join-Path $dir "test.mp4"
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) { choco install ffmpeg -y --no-progress | Out-Null }
ffmpeg -loglevel error -y -f lavfi -i testsrc=size=640x360:rate=30 -t 3 -pix_fmt yuv420p -c:v libx264 $mp4

Write-Host "Explorer running: $([bool](Get-Process explorer -ErrorAction SilentlyContinue))"
foreach ($case in @(@{name = "image"; file = $png }, @{name = "video"; file = $mp4 })) {
    $data = @{
        playlists = @(@{ id = 1; name = "smoke"; files = @($case.file) })
        next_id = 2; active = 1; index = 0; playing = $true; muted = $true; timer_secs = 0
    }
    $data | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $dir "frame-rust-lite.json") -Encoding utf8NoBOM
    $p = Start-Process (Join-Path $dir "frame-rust-lite.exe") -PassThru
    Start-Sleep -Seconds 8
    (New-Object -ComObject Shell.Application).MinimizeAll()
    Start-Sleep -Seconds 4
    if ($p.HasExited) { throw "$($case.name): the program exited with code $($p.ExitCode)" }
    $p.Refresh()
    "{0}: private {1:N1} MB, working set {2:N1} MB, handles {3}" -f $case.name,
        ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $p.HandleCount | Tee-Object -Append smoke-out/memory.txt

    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $shot = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($shot).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $shot.Save("smoke-out/$($case.name).png")
    $samples = foreach ($at in @(@(0.5, 0.5), @(0.8, 0.2), @(0.8, 0.8), @(0.3, 0.7), @(0.95, 0.5))) {
        $c = $shot.GetPixel([int]($b.Width * $at[0]), [int]($b.Height * $at[1]))
        "$($c.R),$($c.G),$($c.B)"
    }
    "{0}: screen {1}x{2}, pixels {3}" -f $case.name, $b.Width, $b.Height, ($samples -join " | ")
    Stop-Process -Id $p.Id -Force
    Start-Sleep -Seconds 2
}

$key = "HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell\FrameRustLite"
if (-not (Test-Path $key)) { throw "the context menu was not registered" }
Get-ChildItem "HKCU:\Software\Classes\FrameRustLite.Menu\shell" | ForEach-Object { $_.PSChildName }
