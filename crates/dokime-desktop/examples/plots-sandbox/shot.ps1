# Dokime — SPDX-License-Identifier: Apache-2.0
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Capture {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    public struct Rect { public int left, top, right, bottom; }
}
"@
[void][Capture]::SetProcessDPIAware()
$window = (Get-Process -Id $env:PLOT_PID).MainWindowHandle
$rect = New-Object Capture+Rect
if ($window -eq [IntPtr]::Zero -or ![Capture]::GetClientRect($window, [ref]$rect)) { throw "No Sandbox Window" }
$bitmap = New-Object System.Drawing.Bitmap($rect.right, $rect.bottom)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$dc = $graphics.GetHdc()
# PW_CLIENTONLY and PW_RENDERFULLCONTENT capture the sandbox even behind another window.
try {
    if (![Capture]::PrintWindow($window, $dc, 3)) { throw "Window Capture Failed" }
} finally {
    $graphics.ReleaseHdc($dc)
    $graphics.Dispose()
}
$bitmap.Save($env:PLOT_SHOT, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()
