# Adds files through Explorer's context menu and reports what arrived.
param([string]$Exe = "target/release/frame-rust-lite.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -Path (Join-Path $PSScriptRoot "menu.cs")
Add-Type -Namespace Native -Name Win -MemberDefinition @'
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
[DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
'@

$dir = Join-Path $env:RUNNER_TEMP "menu"
New-Item -ItemType Directory -Force -Path $dir, "$dir\pics" | Out-Null
Copy-Item $Exe $dir
$app = Join-Path $dir "frame-rust-lite.exe"
$files = foreach ($n in 1..5) {
    $path = "$dir\pics\Foto $n.png"
    $bmp = New-Object System.Drawing.Bitmap 64, 64
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $path
}
# COM reads the real profile, so the real APPDATA is used here.
$settings = Join-Path $env:APPDATA "frame-rust\settings.json"
New-Item -ItemType Directory -Force -Path (Split-Path $settings) | Out-Null
'{"playlists":[{"id":"pl_menu","name":"menu","items":[]}]}' | Set-Content $settings -Encoding utf8NoBOM

function Report($step) {
    $names = (Get-Content $settings -Raw | ConvertFrom-Json).playlists | ForEach-Object { "$($_.name)=$($_.items.Count)" }
    $w = [Native.Win]::FindWindowW("FrameRustLiteMain", [NullString]::Value)
    $shown = if ($w -eq [IntPtr]::Zero) { "no window" } else {
        [Native.Win]::SendMessageW([Native.Win]::GetDlgItem($w, 101), 0x018B, [IntPtr]::Zero, [IntPtr]::Zero)
    }
    "{0}: file {1}; listed {2}; processes {3}" -f $step, ($names -join ","), $shown, @(Get-Process frame-rust-lite -ErrorAction SilentlyContinue).Count
}

$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole("Administrators")
"elevated: $elevated"
$p = Start-Process $app -PassThru
Start-Sleep 5
Report "started"
"running, one file: " + [Shell]::Add(@($files[0]), "menu"); Report "running, one file"
"running, two files: " + [Shell]::Add(@($files[1], $files[2]), "menu"); Report "running, two files"
"running, new list: " + [Shell]::Add(@($files[3]), "Nueva lista…"); Report "running, new list"
Stop-Process -Name frame-rust-lite -Force
Start-Sleep 3
"closed, one file: " + [Shell]::Add(@($files[4]), "menu"); Start-Sleep 5; Report "closed, one file"
Stop-Process -Name frame-rust-lite -Force -ErrorAction SilentlyContinue
