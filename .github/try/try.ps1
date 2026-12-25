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
function Shot($name) {
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $m = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($m); $g.CopyFromScreen(0, 0, 0, 0, $m.Size)
  $s = New-Object System.IO.MemoryStream; $m.Save($s, [System.Drawing.Imaging.ImageFormat]::Jpeg)
  Write-Host "SHOT $name $([Convert]::ToBase64String($s.ToArray()))"
}
function Wins { [W]::All($p.Id) | ForEach-Object { Write-Host "  $_" } }
function Of($c) { $w = [W]::All($p.Id) | Where-Object { $_ -like "$c *" } | Select-Object -First 1; if ($w) { ,($w.Split(' ')[1..4] | ForEach-Object { [int]$_ }) } }
function Cfg { Write-Host ("  cfg: " + ((Get-Content $cfg | Select-String '^(autohide|hide|room|status_order)') -join ' | ')) }
function Click($x, $y, $right) { [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 200; $d, $u = if ($right) { 8, 16 } else { 2, 4 }; [W]::mouse_event($d, 0, 0, 0, 0); Start-Sleep -Milliseconds 60; [W]::mouse_event($u, 0, 0, 0, 0) }
$exe = (Resolve-Path target\debug\pixelperch.exe).Path
$cfg = Join-Path (Split-Path $exe) 'data\config.toml'
mkdir (Split-Path $cfg) -Force | Out-Null
@"
[general]
language = "tr"
[glass]
rim = "halo"
blur = 8
[widgets]
place = "London"
[taskbar]
enabled = true
clock = true
weather = true
bubbles = true
autohide = true
hide = "maximized"
"@ | Set-Content $cfg -Encoding ascii
$p = Start-Process $exe -PassThru; Start-Sleep 15
Write-Host "alive: $(-not $p.HasExited)"; Wins; Cfg; Shot 'start'
$h = Of 'PixelPerchHandle'
if ($h) {
  foreach ($n in 'hide', 'back') {
    $h = Of 'PixelPerchHandle'; Click (($h[0] + $h[2]) / 2) (($h[1] + $h[3]) / 2); Start-Sleep 3
    Write-Host "tab, ${n}:"; Wins; Cfg
  }
}
[W]::SetCursorPos(300, 300) | Out-Null; Start-Sleep 2
$d = Of 'PixelPerchBar'; $y = [int](($d[1] + $d[3]) / 2)
# The clock, dragged to the left in small steps; then a pixel more, which must change nothing.
foreach ($far in 70, 71, 72) {
  $x = $d[2] - 50; [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 300; [W]::mouse_event(2, 0, 0, 0, 0)
  for ($i = 0; $i -le $far; $i += 1) { [W]::SetCursorPos($x - $i, $y) | Out-Null; Start-Sleep -Milliseconds 12 }
  if ($far -eq 72) { Start-Sleep 2; Shot 'drag' }
  [W]::mouse_event(4, 0, 0, 0, 0); Start-Sleep 2; Write-Host "drag $far"; Cfg
  (Get-Content $cfg) -notmatch '^status_order' | Set-Content $cfg -Encoding ascii; Start-Sleep 2
}
Click ($d[2] - 6) $y $true; Start-Sleep 1; Shot 'menu'; Click 634 580; Start-Sleep 2; Write-Host 'menu, Auto-hide:'; Cfg; Click ($d[2] - 6) $y $true; Start-Sleep 1; Shot 'menu2'; Click 300 300; Start-Sleep 1
$c = [int]([System.Windows.Forms.SystemInformation]::VirtualScreen.Width / 2)
[W]::SetCursorPos($c, 5) | Out-Null; Start-Sleep 3; Shot 'island'; [W]::SetCursorPos(300, 300) | Out-Null; Start-Sleep 2
Write-Host "alive: $(-not $p.HasExited)"; Wins
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
