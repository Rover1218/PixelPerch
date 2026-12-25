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
Save ($script:now + "[island]`nmusic_title = true`nmusic_line = true`n"); Start-Sleep 3; Shot 'a3line'
Save ($script:now + "[island]`nmusic_title = true`n"); Start-Sleep 3
$n = Start-Process notepad -WindowStyle Maximized -PassThru; Start-Sleep 6; Shot 'b1maximised'
Save ($script:now + "[island]`nmusic_title = true`ndodge = `"off`"`n"); Start-Sleep 3; Shot 'b2dodgeoff'
Stop-Process -Name notepad -Force -ErrorAction SilentlyContinue; Start-Sleep 2
# Many saves in a row, as a slider makes them.
for ($i = 40; $i -le 64; $i++) { Save ($script:now + "height = $i`n"); Start-Sleep -Milliseconds 90 }
Start-Sleep 3; Shot 'c1height64'
Save ($script:now -replace 'glass', 'light'); Start-Sleep 3; Shot 'c2light'
Save ($script:now + "start_color = `"#FF0000`"`nsearch_color = `"#00FF00`"`n[glass]`nrim = `"halo`"`nrim_color = `"#FF0000`"`n"); Start-Sleep 3; Shot 'c3colours'
Save ($script:now -replace 'bubbles = true', 'bubbles = false' -replace 'weather = true', 'weather = false'); Start-Sleep 3; Shot 'c4bare'
$t.PlaybackStatus = [Windows.Media.MediaPlaybackStatus]::Paused; Start-Sleep 3; Shot 'd1paused'
$t.PlaybackStatus = [Windows.Media.MediaPlaybackStatus]::Playing; Start-Sleep 3; Shot 'd2playing'
Start-Process $exe -ArgumentList '--settings'; Start-Sleep 5; Shot 'e1settings' $true
Write-Host "alive: $(-not $p.HasExited)"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
