# Keeps the tests away from the user's own windows: real clicks and keys only go to the copy of Lumra under test,
# and pictures are only taken while nothing but our own wallpaper and windows can be in them.
Add-Type -Namespace GD -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
[DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern bool GetCursorPos(out P p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint c);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetWindowLong(IntPtr h, int n);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, uint a, out int v, int n);
public struct P { public int X, Y; }
public struct R { public int L, T, Ri, B; }
"@
function Test-Ours([IntPtr]$h, [int[]]$more = @()) {
    $p = [uint32]0; [void][GD.W]::GetWindowThreadProcessId([GD.W]::GetAncestor($h, 2), [ref]$p)
    if ($more -contains $p) { return $true }
    $q = Get-Process -Id $p -ErrorAction SilentlyContinue
    [bool]($q -and $q.Name -eq 'lumra' -and $q.Path -like '*\target\release\lumra.exe')
}
function Real-Pixels { [void][GD.W]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) }
function Assert-Ours([int[]]$more = @()) {
    Real-Pixels
    $p = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$p)
    if (-not (Test-Ours ([GD.W]::WindowFromPoint($p)) $more)) { throw 'the pointer is not over a window of this test, so nothing was clicked' }
}
function Assert-OurKeys([int[]]$more = @()) { if (-not (Test-Ours ([GD.W]::GetForegroundWindow()) $more)) { throw 'the window in front is not part of this test, so no key was pressed' } }
# Covers everything with our own wallpaper and waits until it is really on top.
function Start-Cover([string]$Picture = '', [int]$Seconds = 30) {
    $more = if ($Picture) { "-Picture `"$Picture`"" } else { '' }
    $b = Start-Process (Get-Process -Id $PID).Path -ArgumentList "-NoProfile -WindowStyle Hidden -File `"$PSScriptRoot\backdrop.ps1`" -Seconds $Seconds $more" -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 200; $i++) {
        $h = [GD.W]::FindWindow([NullString]::Value, 'Lumra test backdrop')
        if ($h -ne [IntPtr]::Zero -and [GD.W]::IsWindowVisible($h)) {
            foreach ($top in -1, -2) { [void][GD.W]::SetWindowPos($h, [IntPtr]$top, 0, 0, 0, 0, 0x13) } # above all normal windows, without taking the keyboard
            Start-Sleep -Milliseconds 400; return $b
        }
        Start-Sleep -Milliseconds 200
    }
    Stop-Process $b -ErrorAction SilentlyContinue; throw 'the test wallpaper did not appear'
}
function Assert-Covered($x, $y, $w, $t, $cover) {
    Real-Pixels
    foreach ($i in 0..8) { foreach ($j in 0..8) {
        $p = New-Object GD.W+P; $p.X = $x + [int](($w - 1) * $i / 8); $p.Y = $y + [int](($t - 1) * $j / 8)
        if ($p.Y -ge 1196) { continue }
        $f = [GD.W]::WindowFromPoint($p); $o = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($f, [ref]$o)
        if (-not (Test-Ours $f $cover.Id)) { throw "a window of $((Get-Process -Id $o -ErrorAction SilentlyContinue).Name) is in the way at $($p.X),$($p.Y), so no picture was taken" }
    } }
    # Our glass is wider than its window, and one can see through it. So nothing foreign may lie anywhere above the cover either.
    for ($h = [GD.W]::GetTopWindow([IntPtr]::Zero); $h -ne [IntPtr]::Zero; $h = [GD.W]::GetWindow($h, 2)) {
        if (-not [GD.W]::IsWindowVisible($h)) { continue }
        $o = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($h, [ref]$o)
        $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect($h, [ref]$r); $gone = 0; [void][GD.W]::DwmGetWindowAttribute($h, 14, [ref]$gone, 4)
        if ($gone -or ([int64][GD.W]::GetWindowLong($h, -20) -band 0x20) -or $r.L -ge $x + $w -or $r.Ri -le $x -or $r.T -ge $y + $t -or $r.B -le $y) { continue }
        # The cover reaches over all of it, except that the menu bar pushes it down and the last lines stay free.
        if ($cover -and @($cover.Id) -contains $o) { if ($r.L -le $x -and $r.Ri -ge $x + $w -and $r.T -le [math]::Max($y, 40) -and $r.B -ge [math]::Min($y + $t, 1196)) { return }; continue }
        if (Test-Ours $h) { continue }
        throw "a window of $((Get-Process -Id $o -ErrorAction SilentlyContinue).Name) lies above the cover, so no picture was taken"
    }
    throw 'the cover is not there, so no picture was taken'
}
