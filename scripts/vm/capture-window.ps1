# Capture the QEMU SDL window (WSLg) from the Windows side and crop to the guest
# framebuffer. Used by screenshot.sh in GL mode, where QEMU 6.2's `screendump`
# cannot read virgl scanouts. The window is raised first; anything overlapping
# the guest area will end up in the image.
#   powershell.exe -File capture-window.ps1 -Out C:\path\out.png -Width 1280 -Height 800
param(
  [Parameter(Mandatory = $true)][string]$Out,
  [int]$Width = 0, [int]$Height = 0,
  [string]$Match = "QEMU (canvaswm-vm"
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public class CwmWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[void][CwmWin]::SetProcessDPIAware()
$script:found = [IntPtr]::Zero
[void][CwmWin]::EnumWindows({ param($h, $l)
    $sb = New-Object System.Text.StringBuilder 512; [void][CwmWin]::GetWindowText($h, $sb, 512)
    if ([CwmWin]::IsWindowVisible($h) -and $sb.ToString().StartsWith($Match)) { $script:found = $h; return $false }
    return $true }, [IntPtr]::Zero)
if ($script:found -eq [IntPtr]::Zero) { Write-Error "no window titled '$Match*'"; exit 1 }
$h = $script:found
if ([CwmWin]::IsIconic($h)) { [void][CwmWin]::ShowWindow($h, 9) }
[void][CwmWin]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 400
$r = New-Object CwmWin+RECT; [void][CwmWin]::GetWindowRect($h, [ref]$r)
$w = $r.R - $r.L; $hh = $r.B - $r.T
# WSLg windows include an invisible shadow margin (same on left/right/bottom) and
# a title bar on top; the guest framebuffer is centered horizontally and
# bottom-aligned above the bottom margin.
if ($Width -le 0 -or $Height -le 0 -or $Width -gt $w -or $Height -gt $hh) { $x0 = 0; $y0 = 0; $Width = $w; $Height = $hh }
else { $x0 = [int](($w - $Width) / 2); $y0 = $hh - $x0 - $Height; if ($y0 -lt 0) { $y0 = 0 } }
$bmp = New-Object System.Drawing.Bitmap $Width, $Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L + $x0, $r.T + $y0, 0, 0, (New-Object System.Drawing.Size $Width, $Height))
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
"$Out ${Width}x${Height} (window ${w}x${hh})"
