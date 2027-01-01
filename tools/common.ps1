# Settings shared by install.ps1 and uninstall.ps1. All of them belong to this user only and need no admin rights.
$Home2 = Join-Path $env:USERPROFILE '.config\lumra'
$Exe = Join-Path $Home2 'lumra.exe'
$Before = Join-Path $Home2 'before.json'
$Link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Lumra.lnk'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$cdm = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager'
$adv = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'
# Silent app installs, tips, suggestions and ads. 0 means off.
$Quiet = @(
    foreach ($n in 'SilentInstalledAppsEnabled', 'OemPreInstalledAppsEnabled', 'PreInstalledAppsEnabled', 'SoftLandingEnabled', 'SystemPaneSuggestionsEnabled',
        'SubscribedContent-310093Enabled', 'SubscribedContent-338388Enabled', 'SubscribedContent-338389Enabled', 'SubscribedContent-338393Enabled', 'SubscribedContent-353694Enabled', 'SubscribedContent-353696Enabled') { , @($cdm, $n) }
    , @($adv, 'Start_IrisRecommendations')
    , @($adv, 'ShowSyncProviderNotifications')
    , @('HKCU:\Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement', 'ScoobeSystemSettingEnabled')
    , @('HKCU:\Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo', 'Enabled')
)
# Windows waits until the PC is idle before it starts the programs that belong to signing in. 0 means it does not wait.
$ser = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize'
$Early = @(@($ser, 'StartupDelayInMSec'), @($ser, 'WaitForIdleState'))
# On the lock screen: widgets (weather, stocks and so on), tips, and Windows' own changing pictures.
$lck = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lock Screen'
$Lock = @(@($lck, 'LockScreenWidgetsEnabled'), @($cdm, 'RotatingLockScreenEnabled'), @($cdm, 'RotatingLockScreenOverlayEnabled'), @($cdm, 'SubscribedContent-338387Enabled'))
Add-Type -Namespace Lumra -Name Desk -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool SystemParametersInfo(uint a, uint b, string c, uint d);'
# A value that is not there has to be a real $null: Windows PowerShell 5.1 would write "nothing" into before.json as {}.
function Read-Value($key, $name) { $i = Get-ItemProperty -Path $key -ErrorAction SilentlyContinue; if ($i -and $i.PSObject.Properties[$name]) { $i.$name } else { $null } }
# Puts one value back to what before.json says. A {} in there also means that there was none.
function Set-Old($v) {
    if ($null -eq $v.old -or $v.old -is [Management.Automation.PSCustomObject]) { Remove-ItemProperty $v.key $v.name -ErrorAction SilentlyContinue } else { Set-ItemProperty $v.key $v.name $v.old -Type DWord }
}
# Switches values off and first writes down what they were, but only the first time, so uninstall.ps1 can put them back.
function Set-Off($list) {
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    $new = @($list | Where-Object { $q = $_; -not ($b.values | Where-Object { $_.key -eq $q[0] -and $_.name -eq $q[1] }) })
    if ($new) { $b.values = @($b.values) + @($new | ForEach-Object { [pscustomobject]@{ key = $_[0]; name = $_[1]; old = Read-Value $_[0] $_[1] } }); $b | ConvertTo-Json -Depth 4 | Set-Content $Before }
    foreach ($q in $list) { if (-not (Test-Path $q[0])) { New-Item $q[0] -Force | Out-Null }; Set-ItemProperty $q[0] $q[1] 0 -Type DWord }
}
# Puts single values back to what they were.
function Set-Back($list) {
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    foreach ($q in $list) {
        $v = $b.values | Where-Object { $_.key -eq $q[0] -and $_.name -eq $q[1] }
        if (-not $v) { continue }   # never changed by us
        Set-Old $v
    }
}
function Set-Wallpaper($path) { [void][Lumra.Desk]::SystemParametersInfo(20, 0, $path, 3) }
# Version 0.1.0 had another name. Its folder moves along with the settings, and what Windows knows about it goes.
# before.json moves too, so uninstall.ps1 still knows how Windows was before the first install.
function Move-Old {
    $old = Join-Path $env:USERPROFILE '.config\mac-shell'
    if (-not (Test-Path "$old\mac-shell.exe") -or (Test-Path "$Home2\config.toml")) { return }
    for ($i = 0; $i -lt 40 -and (Get-Process mac-shell -ErrorAction SilentlyContinue); $i++) {
        if ($i % 15 -eq 0) { & "$old\mac-shell.exe" quit }
        Start-Sleep -Milliseconds 200
    }
    if (Get-Process mac-shell -ErrorAction SilentlyContinue) { throw 'mac-shell is still running. Quit it in its menu and try again.' }
    if (Test-Path $Home2) { Remove-Item $Home2 }   # empty, or this ends here
    # Something may hold the folder for a moment after the program has ended. Move-Item would then take only some of the files; this takes all or none.
    for ($i = 1; Test-Path $old; $i++) {
        try { [IO.Directory]::Move($old, $Home2) } catch {
            if ($i -lt 40) { Start-Sleep -Milliseconds 500; continue }
            explorer.exe "$old\mac-shell.exe"
            throw "The folder $old is in use, so nothing was changed. Close what uses it and try again. ($_)"
        }
    }
    foreach ($f in 'view', 'sidebar') { if (Test-Path "$Home2\finder-$f.txt") { Move-Item "$Home2\finder-$f.txt" "$Home2\files-$f.txt" -Force } }
    foreach ($f in Get-ChildItem $Home2 -File | Where-Object { $_.Name -match '\.(toml|json|before)$|^(pins|folders|wallpapers|lock|files-sidebar)\.txt$' }) {
        $t = [IO.File]::ReadAllText($f.FullName)
        $n = $t.Replace('mac-shell:finder', 'lumra:files').Replace('mac-shell:', 'lumra:') -replace '(\.config[\\/]+)mac-shell(?=[\\/])', '${1}lumra' -replace '^# mac-shell settings', '# Lumra settings'
        if ($n -cne $t) { [IO.File]::WriteAllText($f.FullName, $n) }
    }
    foreach ($f in "$Home2\mac-shell.exe", "$Home2\mac-shell.ico", (Join-Path ([Environment]::GetFolderPath('Programs')) 'mac-shell.lnk')) { Remove-Item $f -ErrorAction SilentlyContinue }
    Remove-ItemProperty $RunKey 'mac-shell' -ErrorAction SilentlyContinue
    $w = Read-Value 'HKCU:\Control Panel\Desktop' 'WallPaper'
    if ($w -like "$old\*") { Set-Wallpaper ($Home2 + $w.Substring($old.Length)) }
    'Your settings came along from mac-shell, the earlier name.'
}
# What runs of Lumra for this user. Somebody else who is signed in may have a Lumra of their own.
function Get-Ours { $me = (Get-Process -Id $PID).SessionId; Get-Process lumra -ErrorAction SilentlyContinue | Where-Object SessionId -eq $me }
function Stop-Shell {
    if ((Get-Ours) -and (Test-Path $Exe)) {
        & $Exe quit
        for ($i = 0; $i -lt 30 -and (Get-Ours); $i++) { Start-Sleep -Milliseconds 200 }
    }
}
# Ends Lumra and all its windows for uninstalling, and tells whether that worked. Files goes on until it has copied everything.
function Stop-All {
    if (-not (Get-Ours)) { return $true }
    if (Test-Path $Exe) { & $Exe quit }
    for ($i = 0; $i -lt 60; $i++) {
        $p = @(Get-Ours); if (-not $p) { return $true }
        if ($i -eq 10) { foreach ($q in $p) { [void]$q.CloseMainWindow() } }   # a window that was open without the desktop
        Start-Sleep -Milliseconds 250
    }
    $false
}
# Tells how it went: in a window when the script has $Window, and otherwise in the terminal.
function Say($text, $icon) {
    if (-not $Window) { return $text }
    # Windows lets a hidden program like this one only come to the front after some input, so this presses a key that nothing uses.
    try {
        Add-Type -Namespace Lumra -Name Key -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);'
        foreach ($up in 0, 2) { [Lumra.Key]::keybd_event(0xE8, 0, $up, [UIntPtr]::Zero) }
        Start-Sleep -Milliseconds 50
    } catch { }   # the message matters more
    Add-Type -AssemblyName System.Windows.Forms
    $top = [Enum]::ToObject([Windows.Forms.MessageBoxOptions], 0x50000)   # in front and above all windows, or nobody may see it
    [void][Windows.Forms.MessageBox]::Show($text, 'Lumra', 'OK', $icon, 'Button1', $top)
}
