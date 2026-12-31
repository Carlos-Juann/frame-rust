# Starts the release build with a one-file playlist and reports whether it stays up and what it uses.
param([string]$Exe = "target/release/frame-rust-lite.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

Add-Type -Namespace Native -Name Screen -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hwnd);
[DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SetWindowTextW(IntPtr hwnd, string text);
[DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
'@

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

# The playlists are shared with the full version, in its settings file.
$env:APPDATA = Join-Path $dir "appdata"
New-Item -ItemType Directory -Force -Path (Join-Path $env:APPDATA "frame-rust") | Out-Null
$settings = Join-Path $env:APPDATA "frame-rust\settings.json"
function Key($path) { $path.Replace("\", "/").ToLowerInvariant() }
function WriteJson($value, $path) { $value | ConvertTo-Json -Depth 5 | Set-Content $path -Encoding utf8NoBOM }
function ReadSettings { Get-Content $settings -Raw | ConvertFrom-Json }
WriteJson @{
    favorites = @("keep me")
    playlists = @(@{ id = "pl_smoke"; name = "smoke"; items = @(Key $png) })
} $settings
$common = @{ index = 0; playing = $true; muted = $true; timer_secs = 0 }

function Pixels($name) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $shot = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    # CopyFromScreen leaves layered windows out; BitBlt with CAPTUREBLT includes them.
    $canvas = [System.Drawing.Graphics]::FromImage($shot)
    $to = $canvas.GetHdc()
    $from = [Native.Screen]::GetDC([IntPtr]::Zero)
    [void][Native.Screen]::BitBlt($to, 0, 0, $b.Width, $b.Height, $from, $b.X, $b.Y, 0x40CC0020)
    [void][Native.Screen]::ReleaseDC([IntPtr]::Zero, $from)
    $canvas.ReleaseHdc($to)
    $canvas.Dispose()
    $shot.Save("smoke-out/$name.png")
    foreach ($at in @(@(0.5, 0.5), @(0.8, 0.2), @(0.8, 0.8), @(0.3, 0.7), @(0.95, 0.5))) {
        $c = $shot.GetPixel([int]($b.Width * $at[0]), [int]($b.Height * $at[1]))
        "$($c.R),$($c.G),$($c.B)"
    }
}

Write-Host "Explorer running: $([bool](Get-Process explorer -ErrorAction SilentlyContinue))"
foreach ($case in @(@{name = "image"; file = $png }, @{name = "video"; file = $mp4 })) {
    $data = $common.Clone()
    if ($case.name -eq "image") {
        $data.active = "pl_smoke"
    } else {
        # A list as 3.4.0.7 stored it; it has to move to the shared file.
        $data.active = 1
        $data.playlists = @(@{ id = 1; name = "old"; files = @($case.file) })
    }
    WriteJson $data (Join-Path $dir "frame-rust-lite.json")
    $p = Start-Process (Join-Path $dir "frame-rust-lite.exe") -PassThru
    Start-Sleep -Seconds 8
    (New-Object -ComObject Shell.Application).MinimizeAll()
    Start-Sleep -Seconds 4
    if ($p.HasExited) { throw "$($case.name): the program exited with code $($p.ExitCode)" }
    $p.Refresh()
    "{0}: private {1:N1} MB, working set {2:N1} MB, handles {3}" -f $case.name,
        ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $p.HandleCount | Tee-Object -Append smoke-out/memory.txt

    $samples = Pixels $case.name
    "{0}: pixels {1}" -f $case.name, ($samples -join " | ")
    Stop-Process -Id $p.Id -Force
    if ($case.name -eq "image" -and ($samples -notcontains "255,0,0")) { throw "the picture is not on the desktop" }
    Start-Sleep -Seconds 2
}

$shared = ReadSettings
if ($shared.favorites[0] -ne "keep me") { throw "a setting of the full version was lost" }
if (($shared.playlists.name -join ",") -ne "smoke,old") { throw "playlists: $($shared.playlists.name)" }
if ($shared.playlists[1].items[0] -ne (Key $mp4)) { throw "item: $($shared.playlists[1].items)" }
"shared file: ok"

# With the full version open, nothing may be written.
$full = New-Object System.Threading.Mutex($false, "Local\frame-rust-ui-single-instance-v1")
$before = Get-Content $settings -Raw
$data = $common.Clone()
$data.active = 2
$data.shuffle = $true
$data.playlists = @(@{ id = 2; name = "waiting"; files = @($png) })
WriteJson $data (Join-Path $dir "frame-rust-lite.json")
$p = Start-Process (Join-Path $dir "frame-rust-lite.exe") -PassThru
Start-Sleep -Seconds 5
if ((Get-Content $settings -Raw) -ne $before) { throw "written while the full version was open" }
# What is waiting is shown anyway.
(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Sleep -Seconds 3
if ((Pixels "waiting") -notcontains "255,0,0") { throw "a waiting file is not shown" }
$full.Dispose()
Start-Sleep -Seconds 4
if ((ReadSettings).playlists.name -notcontains "waiting") { throw "not written after the full version closed" }
"full version open: ok"

# Opening another version closes the one running; a changed title stands for an older one.
$window = [Native.Screen]::FindWindowW("FrameRustLiteMain", [NullString]::Value)
[void][Native.Screen]::SetWindowTextW($window, "frame-rust lite 0.0")
$next = Start-Process (Join-Path $dir "frame-rust-lite.exe") -PassThru
Start-Sleep -Seconds 6
if (-not $p.HasExited) { throw "the other version is still running" }
if ($next.HasExited) { throw "the new one did not stay" }
Stop-Process -Id $next.Id -Force
"version replacement: ok"

$key = "HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell\FrameRustLite"
if (-not (Test-Path $key)) { throw "the context menu was not registered" }
Get-ChildItem "HKCU:\Software\Classes\FrameRustLite.Menu\shell" | ForEach-Object { $_.PSChildName }
