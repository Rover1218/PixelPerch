$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W {
  public struct R { public int L, T, Rr, B; }
  delegate bool E(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(E e, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public static List<string> All(uint pid) { var o = new List<string>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var s = new StringBuilder(99); GetClassName(h, s, 99); R r; GetWindowRect(h, out r); o.Add(s + " " + r.L + " " + r.T + " " + r.Rr + " " + r.B); } return true; }, IntPtr.Zero); return o; }
}
'@
[W]::SetProcessDPIAware() | Out-Null

function Shot($name, $full) {
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $m = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($m); $g.CopyFromScreen(0, 0, 0, 0, $m.Size)
  if (-not $full) {
    $n = New-Object System.Drawing.Bitmap $b.Width, 140
    $h = [System.Drawing.Graphics]::FromImage($n); $h.DrawImage($m, 0, 0); 
    $h.DrawImage($m, (New-Object System.Drawing.Rectangle 0, 60, $b.Width, 80), (New-Object System.Drawing.Rectangle 0, ($b.Height - 80), $b.Width, 80), [System.Drawing.GraphicsUnit]::Pixel)
    $m = $n
  }
  $s = New-Object System.IO.MemoryStream; $m.Save($s, [System.Drawing.Imaging.ImageFormat]::Jpeg)
  Write-Host "SHOT $name $([Convert]::ToBase64String($s.ToArray()))"
}
function Click($x, $y, $right) { [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 200; $d, $u = if ($right) { 8, 16 } else { 2, 4 }; [W]::mouse_event($d, 0, 0, 0, 0); Start-Sleep -Milliseconds 60; [W]::mouse_event($u, 0, 0, 0, 0) }
$exe = (Resolve-Path target\debug\pixelperch.exe).Path
$cfg = Join-Path (Split-Path $exe) 'data\config.toml'
mkdir (Split-Path $cfg) -Force | Out-Null
# As Settings saves: a file beside it, moved over it.
function Save($text) { [IO.File]::WriteAllText("$cfg.tmp", $text); Move-Item "$cfg.tmp" $cfg -Force }
$script:now = "theme = `"glass`"`n[general]`nlanguage = `"en`"`n[widgets]`nplace = `"London`"`n[taskbar]`nenabled = true`nclock = true`nweather = true`nbubbles = true`ncodex = true`nclaude = true`ndevices = true`n"
Save $script:now
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
$p = Start-Process $exe -PassThru; Start-Sleep 12
Shot 'a0'
# A player without sound: Windows' media controls show it all the same.
[Windows.Media.Playback.MediaPlayer, Windows.Media.Playback, ContentType = WindowsRuntime] | Out-Null
[Windows.Media.SystemMediaTransportControls, Windows.Media, ContentType = WindowsRuntime] | Out-Null
$mp = New-Object Windows.Media.Playback.MediaPlayer
$mp.CommandManager.IsEnabled = $false
$t = $mp.SystemMediaTransportControls
$t.IsEnabled = $true; $t.IsPlayEnabled = $true; $t.IsPauseEnabled = $true
$t.DisplayUpdater.Type = [Windows.Media.MediaPlaybackType]::Music
$t.DisplayUpdater.MusicProperties.Title = 'A Test Song'
$t.DisplayUpdater.MusicProperties.Artist = 'Nobody'
$t.DisplayUpdater.Update()
$t.PlaybackStatus = [Windows.Media.MediaPlaybackStatus]::Playing
Write-Host "player: $($t.PlaybackStatus)"
Start-Sleep 5; Shot 'a1music'
Save ($script:now + "[island]`nmusic_title = true`n"); Start-Sleep 3; Shot 'a2title'
Save ($script:now + "height = 60`n"); Start-Sleep 3; Shot 'b1height'
# Another program holds the file while it is read.
[IO.File]::WriteAllText("$cfg.tmp", ($script:now -replace 'glass', 'light')); Move-Item "$cfg.tmp" $cfg -Force
$f = [IO.File]::Open($cfg, 'Open', 'Read', 'None'); Start-Sleep 2; Shot 'b2locked'; $f.Close(); Start-Sleep 2; Shot 'b3unlocked'
Save $script:now; Start-Sleep 2
Start-Process notepad -WindowStyle Maximized; Start-Sleep 5; Shot 'c1maximised'
Start-Process $exe -ArgumentList '--settings'; Start-Sleep 5
Click 922 676; Start-Sleep 3; Shot 'c2keep' $true
Click 180 276; Start-Sleep 2; Shot 'c3appearance' $true
Get-Content $cfg | Select-String dodge | Write-Host
Write-Host "alive: $(-not $p.HasExited)"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
