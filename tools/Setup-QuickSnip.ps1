# Register QuickSnip for the current Windows account. Windows Settings chooses
# the default. No administrator access or startup entry is required.
[CmdletBinding()]
param([switch]$Remove, [switch]$OpenSettings, [switch]$StartAtLogin)
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'QuickSnip.exe'
if (!(Test-Path -LiteralPath $source -PathType Leaf)) {
    $source = Join-Path (Split-Path -Parent $PSScriptRoot) 'dist\QuickSnip.exe'
}
$folder = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\QuickSnip'
$exe = Join-Path $folder 'QuickSnip.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Snip with QuickSnip.lnk'
$registered = 'Software\RegisteredApplications'
$cap = 'Software\QuickSnip\Capabilities'
$progId = 'QuickSnip.ScreenClip'
$cls = "Software\Classes\$progId"
$cu = [Microsoft.Win32.Registry]::CurrentUser
$command = '"' + $exe + '" --screenclip "%1"'
$icon = '"' + $exe + '",0'
$url = 'ms-settings:defaultapps?registeredAppUser=QuickSnip'
$run = 'Software\Microsoft\Windows\CurrentVersion\Run'
$startupCommand = '"' + $exe + '" --tray'
$shell = New-Object -ComObject WScript.Shell

function Read-QuickSnipValue([string]$Key,[string]$Name) {
    $k = $cu.OpenSubKey($Key)
    if ($null -ne $k) {
        try { $k.GetValue($Name) } finally { $k.Close() }
    }
}

function Write-QuickSnipValue([string]$Key,[string]$Name,[string]$Value) {
    $k = $cu.CreateSubKey($Key)
    try { $k.SetValue($Name,$Value,[Microsoft.Win32.RegistryValueKind]::String) }
    finally { $k.Close() }
}

function Stop-QuickSnipCopy {
    $running = @(Get-Process -Name QuickSnip -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })
    if (!$running.Count) { return }
    if ($running.Count -ne 1 -or $running[0].MainWindowTitle -or !$running[0].Responding) {
        throw 'Finish your selection and close QuickSnip before continuing.'
    }
    Start-Process -FilePath $exe -ArgumentList '--quit' -WindowStyle Hidden -Wait
    if (!$running[0].WaitForExit(5000)) { throw 'Please exit the existing copy of QuickSnip.' }
}

if (Test-Path -LiteralPath $link) {
    if ($shell.CreateShortcut($link).TargetPath -ne $exe) {
        throw 'The Start menu shortcut already belongs to another program.'
    }
}
$oldCommand = Read-QuickSnipValue "$cls\shell\open\command" ''
$oldCap = Read-QuickSnipValue $registered 'QuickSnip'
if (($oldCommand -and $oldCommand -ne $command) -or ($oldCap -and $oldCap -ne $cap)) {
    throw 'A different QuickSnip registration already exists.'
}
if ((Test-Path -LiteralPath $exe) -and !$oldCommand) {
    throw 'An unmanaged QuickSnip.exe already exists at the installation location.'
}
$startup = Read-QuickSnipValue $run 'QuickSnip'
if ($StartAtLogin -and !$Remove) {
    if ($null -ne $startup -and $startup -ne $startupCommand) {
        throw 'A different QuickSnip startup entry is already registered.'
    }
    if ($startupCommand.Length -ge 260) { throw 'The startup command exceeds the Windows length limit.' }
}
if ($Remove) {
    $choice = Read-QuickSnipValue 'Software\Microsoft\Windows\Shell\Associations\UrlAssociations\ms-screenclip\UserChoice' 'ProgId'
    if ($choice -eq $progId) {
        Start-Process -FilePath $url
        throw 'Choose Snipping Tool for MS-SCREENCLIP in Windows Settings, then repeat removal.'
    }
    if ($oldCommand -ne $command -or $oldCap -ne $cap) {
        throw 'No matching QuickSnip installation was found.'
    }
    Stop-QuickSnipCopy
    if ($startup -eq $startupCommand) {
        $k = $cu.OpenSubKey($run,$true)
        try { $k.DeleteValue('QuickSnip',$false) } finally { $k.Close() }
    }
    $prefs = $cu.OpenSubKey('Software\QuickSnip\Preferences',$true)
    if ($null -ne $prefs) {
        try { $prefs.DeleteValue('History',$false); $prefs.DeleteValue('Preview',$false); $prefs.DeleteValue('Recents',$false) } finally { $prefs.Close() }
    }
    if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link }
    $k = $cu.OpenSubKey($registered,$true)
    try { $k.DeleteValue('QuickSnip',$false) } finally { $k.Close() }
    $cu.DeleteSubKeyTree($cls,$false)
    $cu.DeleteSubKeyTree($cap,$false)
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe }
    if ((Test-Path -LiteralPath $folder) -and !(Get-ChildItem -LiteralPath $folder -Force)) {
        Remove-Item -LiteralPath $folder
    }
    Write-Output 'QuickSnip registration and Start shortcut removed.'
} else {
    if (!(Test-Path -LiteralPath $source -PathType Leaf)) {
        throw 'Place the script beside QuickSnip.exe or build the distribution first.'
    }
    $hash = (Get-FileHash -LiteralPath $source).Hash
    if (!(Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $exe).Hash -ne $hash) {
        Stop-QuickSnipCopy
        [void][IO.Directory]::CreateDirectory($folder)
        Copy-Item -LiteralPath $source -Destination $exe -Force
        if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash) { throw 'Installed file differs from source.' }
    }
    $description = 'Drag a rectangle to copy a screenshot to the clipboard.'
    Write-QuickSnipValue $cls '' 'QuickSnip screen capture'
    Write-QuickSnipValue $cls 'URL Protocol' ''
    Write-QuickSnipValue "$cls\Application" 'ApplicationName' 'QuickSnip'
    Write-QuickSnipValue "$cls\Application" 'ApplicationDescription' $description
    Write-QuickSnipValue "$cls\Application" 'ApplicationIcon' $icon
    Write-QuickSnipValue "$cls\DefaultIcon" '' $icon
    Write-QuickSnipValue "$cls\shell\open\command" '' $command
    Write-QuickSnipValue $cap 'ApplicationName' 'QuickSnip'
    Write-QuickSnipValue $cap 'ApplicationDescription' $description
    Write-QuickSnipValue $cap 'ApplicationIcon' $icon
    Write-QuickSnipValue "$cap\URLAssociations" 'ms-screenclip' $progId
    Write-QuickSnipValue $registered 'QuickSnip' $cap
    $shortcut = $shell.CreateShortcut($link)
    $shortcut.TargetPath = $exe
    $shortcut.Arguments = ''
    $shortcut.Description = 'Open QuickSnip to capture, edit and review snips'
    $shortcut.WorkingDirectory = $folder
    $shortcut.IconLocation = "$exe,0"
    $shortcut.Save()
    if ($StartAtLogin) { Write-QuickSnipValue $run 'QuickSnip' $startupCommand }
    Write-Output "QuickSnip registered. Start menu shortcut saved to $link"
}

# Ask Explorer to refresh its associations without restarting the shell.
if (!('QuickSnipShell' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class QuickSnipShell {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(uint eventId, uint flags, IntPtr item1, IntPtr item2);
}
"@
}
[QuickSnipShell]::SHChangeNotify(0x08000000,0,[IntPtr]::Zero,[IntPtr]::Zero)
if ($OpenSettings -and !$Remove) { Start-Process -FilePath $url }
