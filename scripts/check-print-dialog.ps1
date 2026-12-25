# Opens the print dialog of Windows from Glimt, takes a picture of the screen
# and closes the dialog. Fails if no dialog is seen. Nothing is printed.
#   powershell -File scripts/check-print-dialog.ps1 GLIMT.EXE FILE.pdf PICTURE.png
param([string]$Glimt, [string]$Document, [string]$Picture)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public class Seen {
  public IntPtr Handle; public uint Process; public string Title; public string Class;
  public int Width; public int Height; public bool Enabled;
}
public static class Desktop {
  delegate bool Each(IntPtr window, IntPtr data);
  [StructLayout(LayoutKind.Sequential)] struct Box { public int L, T, R, B; }
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr data);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr w);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Box box);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint process);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr w, int what, out int value, int size);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr w, uint message, IntPtr a, IntPtr b);
  public static void Close(IntPtr w) { PostMessage(w, 0x10, IntPtr.Zero, IntPtr.Zero); }
  public static List<Seen> Windows() {
    var all = new List<Seen>();
    EnumWindows(delegate(IntPtr w, IntPtr data) {
      int hidden = 0;
      DwmGetWindowAttribute(w, 14, out hidden, 4);
      if (!IsWindowVisible(w) || hidden != 0) return true;
      Box box; GetWindowRect(w, out box);
      uint process; GetWindowThreadProcessId(w, out process);
      var title = new StringBuilder(256); GetWindowText(w, title, 256);
      var name = new StringBuilder(256); GetClassName(w, name, 256);
      all.Add(new Seen { Handle = w, Process = process, Title = title.ToString(), Class = name.ToString(),
        Width = box.R - box.L, Height = box.B - box.T, Enabled = IsWindowEnabled(w) });
      return true;
    }, IntPtr.Zero);
    return all;
  }
}
'@

function Save-Screen {
  $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
  [System.Drawing.Graphics]::FromImage($b).CopyFromScreen($s.Location, [System.Drawing.Point]::Empty, $s.Size)
  $b.Save([System.IO.Path]::GetFullPath((Join-Path (Get-Location) $Picture)))
}

$Glimt = (Resolve-Path $Glimt).Path
$before = @([Desktop]::Windows() | ForEach-Object { $_.Handle })
$env:GLIMT_SMOKE_SECONDS = '90'
$env:GLIMT_SMOKE_LOOK = 'light'
$env:GLIMT_SMOKE_PRINT = 'dialog'
$out = [System.IO.Path]::GetTempFileName()
$err = [System.IO.Path]::GetTempFileName()
$app = Start-Process $Glimt $Document -PassThru -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError $err
$null = $app.Handle
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$dialog = $null
while (-not $dialog -and $clock.Elapsed.TotalSeconds -lt 60 -and -not $app.HasExited) {
  Start-Sleep -Milliseconds 500
  $new = @([Desktop]::Windows() | Where-Object { $before -notcontains $_.Handle })
  # Newer systems show the dialog from a program of its own.
  $dialog = $new | Where-Object {
    $name = (Get-Process -Id $_.Process -ErrorAction SilentlyContinue).ProcessName
    $_.Width -gt 200 -and $_.Height -gt 200 -and $_.Title -notlike '*Glimt' -and
      ($_.Process -eq $app.Id -or $name -match 'PrintDialog|ApplicationFrameHost')
  } | Select-Object -First 1
}
"dialog seen: $([bool]$dialog) after $([int]$clock.Elapsed.TotalSeconds) s"
# Time to draw itself.
Start-Sleep -Seconds 3
Save-Screen
[Desktop]::Windows() | Where-Object { $before -notcontains $_.Handle } |
  ForEach-Object { "window: '$($_.Title)' class=$($_.Class) $($_.Width)x$($_.Height) enabled=$($_.Enabled) process=$((Get-Process -Id $_.Process -ErrorAction SilentlyContinue).ProcessName)" }
if ($dialog) {
  [Desktop]::Close($dialog.Handle)
  for ($i = 0; $i -lt 20 -and -not (Select-String -Quiet 'printed=' $out); $i++) { Start-Sleep -Milliseconds 500 }
}
if (-not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
$said = @(Get-Content $out) + @(Get-Content $err)
$said
if (-not $dialog) { '::error::the print dialog was not seen'; exit 1 }
if (-not ($said -match 'printed=Ended\(Ok')) { '::error::closing the dialog did not end the printing'; exit 1 }
'print dialog ok'
