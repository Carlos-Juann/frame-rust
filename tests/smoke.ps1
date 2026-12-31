# Starts the release build with a one-file playlist and reports whether it stays up and what it uses.
param([string]$Exe = "target/release/frame-rust-lite.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

Add-Type -Namespace Native -Name Screen -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hwnd);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr a, string c, string t);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetLong(IntPtr h, int i);
[DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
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

Write-Host "Explorer running: $([bool](Get-Process explorer -ErrorAction SilentlyContinue))"
foreach ($case in @(@{name = "image"; file = $png }, @{name = "video"; file = $mp4 }, @{name = "image-again"; file = $png })) {
    $data = @{
        playlists = @(@{ id = 1; name = "smoke"; files = @($case.file) })
        next_id = 2; active = 1; index = 0; playing = $true; muted = $true; timer_secs = 0
    }
    $data | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $dir "frame-rust-lite.json") -Encoding utf8NoBOM
    $p = Start-Process (Join-Path $dir "frame-rust-lite.exe") -PassThru
    Start-Sleep -Seconds 8
    (New-Object -ComObject Shell.Application).MinimizeAll()
    Start-Sleep -Seconds 4
    $progman = [Native.Screen]::FindWindowW("Progman", [NullString]::Value)
    $child = [IntPtr]::Zero
    while (($child = [Native.Screen]::FindWindowExW($progman, $child, [NullString]::Value, [NullString]::Value)) -ne [IntPtr]::Zero) {
        $class = [System.Text.StringBuilder]::new(64)
        [void][Native.Screen]::GetClassNameW($child, $class, 64)
        "TREE {0}: {1} {2:x} visible={3} style={4:x} ex={5:x}" -f $case.name, $class, [int64]$child,
            [Native.Screen]::IsWindowVisible($child), [int64][Native.Screen]::GetLong($child, -16), [int64][Native.Screen]::GetLong($child, -20)
    }
    if ($p.HasExited) { throw "$($case.name): the program exited with code $($p.ExitCode)" }
    $p.Refresh()
    "{0}: private {1:N1} MB, working set {2:N1} MB, handles {3}" -f $case.name,
        ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $p.HandleCount | Tee-Object -Append smoke-out/memory.txt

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
    $shot.Save("smoke-out/$($case.name).png")
    $samples = foreach ($at in @(@(0.5, 0.5), @(0.8, 0.2), @(0.8, 0.8), @(0.3, 0.7), @(0.95, 0.5))) {
        $c = $shot.GetPixel([int]($b.Width * $at[0]), [int]($b.Height * $at[1]))
        "$($c.R),$($c.G),$($c.B)"
    }
    "{0}: screen {1}x{2}, pixels {3}" -f $case.name, $b.Width, $b.Height, ($samples -join " | ")
    Stop-Process -Id $p.Id -Force
    Get-ChildItem -Recurse -Filter frl.log -Path $dir, . -ErrorAction SilentlyContinue | ForEach-Object { Get-Content $_.FullName | ForEach-Object { "LOG $_" }; Remove-Item $_.FullName }
    Start-Sleep -Seconds 2
}

$key = "HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell\FrameRustLite"
if (-not (Test-Path $key)) { throw "the context menu was not registered" }
Get-ChildItem "HKCU:\Software\Classes\FrameRustLite.Menu\shell" | ForEach-Object { $_.PSChildName }
