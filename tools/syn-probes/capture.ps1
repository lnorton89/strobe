<#
.SYNOPSIS
    Saves a PNG of a window's client area with PrintWindow, even behind other
    windows. Used to read the probe scenes' strip charts (README.md).
.EXAMPLE
    .\capture.ps1 -Title 'Synesthesia Visualizer' -Out env-1.png
    .\capture.ps1 -Title 'Synesthesia Visualizer' -Out burst -Count 5 -IntervalMs 400
#>
param(
    [Parameter(Mandatory = $true)][string]$Title,
    [Parameter(Mandatory = $true)][string]$Out,
    [int]$Count = 1,
    [int]$IntervalMs = 500
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ProbeWin {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
# Without this, a scaled display (the T480 runs at 117%) reports a smaller
# client area and the capture is cropped.
[void][ProbeWin]::SetProcessDPIAware()
$h = [ProbeWin]::FindWindow([NullString]::Value, $Title)
if ($h -eq [IntPtr]::Zero) { throw "No window titled '$Title'" }
$r = New-Object ProbeWin+RECT
[void][ProbeWin]::GetClientRect($h, [ref]$r)
$w = $r.R - $r.L; $hh = $r.B - $r.T
if ($w -le 0 -or $hh -le 0) { throw "Window '$Title' has no client area (minimised?)" }
for ($i = 1; $i -le $Count; $i++) {
    $bmp = New-Object System.Drawing.Bitmap $w, $hh
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    # 1 = client area only, 2 = full content (DirectX/GL surfaces).
    [void][ProbeWin]::PrintWindow($h, $dc, 3)
    $g.ReleaseHdc($dc); $g.Dispose()
    $path = if ($Count -eq 1) { $Out } else { "$Out-$i.png" }
    $bmp.Save($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Write-Host "saved $path (${w}x$hh)"
    if ($i -lt $Count) { Start-Sleep -Milliseconds $IntervalMs }
}
