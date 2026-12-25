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
$tb = "[general]`nlanguage = `"tr`"`n[widgets]`nplace = `"London`"`n[taskbar]`nenabled = true`nclock = true`nweather = true`n"
Save ($tb + "width = `"full`"`n")
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
$p = Start-Process $exe -PassThru; Start-Sleep 12
Shot 'full-centre'
Save ($tb + "width = `"full`"`nalign = `"left`"`n"); Start-Sleep 4; Shot 'full-left'
Save ($tb + "align = `"left`"`n"); Start-Sleep 4; Shot 'fit-left'
[W]::SetCursorPos(30, 740) | Out-Null; Start-Sleep 2; Shot 'fit-left-hover'; [W]::SetCursorPos(500, 300) | Out-Null
Save ($tb + "shape = `"island`"`ngap = 8`nalign = `"left`"`n"); Start-Sleep 4; Shot 'island-left'
Save ($tb + "edge = `"top`"`nwidth = `"full`"`nalign = `"left`"`n"); Start-Sleep 4; Shot 'top-left'
Save ($tb + "width = `"full`"`n"); Start-Sleep 3
Start-Process $exe -ArgumentList '--settings'; Start-Sleep 5
Click 180 387; Start-Sleep 2; [W]::mouse_event(0x800, 0, 0, [uint32]4294967056, 0) ; Start-Sleep 2; Shot 'settings' $true
Write-Host "alive: $(-not $p.HasExited)"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
