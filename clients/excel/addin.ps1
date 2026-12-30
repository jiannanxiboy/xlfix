# PowerShell 7 x64. Only touch fresh, per-user keys owned by this build.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('Register','Unregister','Status')][string]$Action,
      [switch]$ManualLoad)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') { throw 'Use PowerShell 7 x64 on Windows' }
$id = 'xlfix.Excel'
$clsid = '{A28AAFC0-9F8B-484A-A9AE-C51C60CC6484}'
$bin = if (Test-Path -LiteralPath "$PSScriptRoot/Cargo.toml") { "$PSScriptRoot\target\release" } else { $PSScriptRoot }
$dll = [IO.Path]::GetFullPath("$bin\xlfix_excel.dll")
$exe = [IO.Path]::GetFullPath("$bin\xlfix_desktop.exe")
$keys = @("Software\Classes\CLSID\$clsid", "Software\Classes\$id", "Software\Microsoft\Office\Excel\Addins\$id")
$user = [Microsoft.Win32.Registry]::CurrentUser
$owner = 'xlfixClientDll'

function Test-LocalRegistration([string]$Key) {
    $item = $user.OpenSubKey($Key)
    if (!$item) { return $false }
    try {
        if ($item.GetValue($owner) -ne $dll) { throw "Refusing to modify unrelated registration: $Key" }
        return $true
    } finally { $item.Dispose() }
}

if ($Action -eq 'Status') {
    foreach ($key in $keys) {
        [pscustomobject]@{Key=$key; Registered=(Test-LocalRegistration $key); Dll=$dll}
    }
    return
}
if ($Action -eq 'Unregister') {
    $owned = @($keys | Where-Object { Test-LocalRegistration $_ })
    [array]::Reverse($owned)
    foreach ($key in $owned) { $user.DeleteSubKeyTree($key, $false) }
    return
}

if (!(Test-Path -LiteralPath $dll -PathType Leaf) -or !(Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw 'Build both release targets before registration'
}
foreach ($key in $keys) {
    if ((Test-Path -LiteralPath "HKCU:\$key") -or (Test-Path -LiteralPath "HKLM:\$key")) {
        throw "Existing registration, nothing changed: $key"
    }
}
$created = @()
try {
    for ($i = 0; $i -lt $keys.Count; $i++) {
        $key = $user.CreateSubKey($keys[$i])
        try {
            $key.SetValue($owner, $dll)
            $created += $keys[$i]
            switch ($i) {
                0 {
                    $key.SetValue('', 'bg Excel Client')
                    $server = $key.CreateSubKey('InprocServer32')
                    try {
                        $server.SetValue('', $dll)
                        $server.SetValue('ThreadingModel', 'Apartment')
                    } finally { $server.Dispose() }
                    $prog = $key.CreateSubKey('ProgID')
                    try { $prog.SetValue('', $id) } finally { $prog.Dispose() }
                }
                1 {
                    $entry = $key.CreateSubKey('CLSID')
                    try { $entry.SetValue('', $clsid) } finally { $entry.Dispose() }
                }
                2 {
                    $key.SetValue('FriendlyName', 'bg')
                    $key.SetValue('Description', '在本机诊断、修复和优化 XLSX 与 XLS 工作簿，另存为新副本')
                    $key.SetValue('LoadBehavior', $(if ($ManualLoad) { 0 } else { 3 }), [Microsoft.Win32.RegistryValueKind]::DWord)
                }
            }
        } finally { $key.Dispose() }
    }
} catch {
    foreach ($key in $created) {
        if (Test-LocalRegistration $key) { $user.DeleteSubKeyTree($key, $false) }
    }
    throw
}
