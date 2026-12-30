# PowerShell 7 x64, desktop Excel. -InstalledDir tests auto-load without changing registration.
param([switch]$Ribbon, [switch]$Export, [switch]$Isolated, [ValidateRange(1,100)][int]$ExternalRounds = 1, [string]$InstalledDir)
$ErrorActionPreference='Stop'
if ($Isolated) {
    if ($Ribbon) { throw '-Ribbon needs a registered Excel add-in' }
    if ([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') { throw 'Use pwsh -STA' }
    Add-Type -Path "$PSScriptRoot/smoke-isolated.cs"
}
if ($Export) { . "$PSScriptRoot/smoke-export.ps1" }
if (!('ClientWindow' -as [type])) {
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ClientWindow {
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
'@
}

function Invoke-ClientCommand([string]$Command, [string]$Source, $Button = $null, [switch]$CloseHost,
                              [string]$Callback = $Command) {
    $before = @(Get-Process -Name xlfix_desktop -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    if ($null -ne $Button) {
        $Button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    } else {
        $null = $obj.GetType().InvokeMember($Callback,[Reflection.BindingFlags]::InvokeMethod,$null,$obj,@('smoke'))
    }
    $callbackMs = $timer.ElapsedMilliseconds
    $child = $null
    $snapshot = $null
    try {
        do {
            $child = Get-Process -Name xlfix_desktop -ErrorAction SilentlyContinue |
                Where-Object { $_.Id -notin $before -and $_.Path -eq $desktop } | Select-Object -First 1
            if ($child -and $child.MainWindowHandle -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 20
        } while ($timer.Elapsed.TotalSeconds -lt 10)
        if (!$child -or $child.MainWindowHandle -eq [IntPtr]::Zero) { throw "No diagnostic window for $Command" }
        $opened = $timer.ElapsedMilliseconds
        $proc = Get-CimInstance Win32_Process -Filter "ProcessId=$($child.Id)"
        if ($proc.ParentProcessId -ne $(if ($Isolated) { $PID } else { $excelId })) { $child = $null; throw 'Unexpected window owner' }
        if ($proc.CommandLine -ne ('"' + $desktop + '" --xlfix-pipe-v1')) { throw 'Unexpected command line' }
        do {
            $child.Refresh()
            $status = $child.MainWindowTitle
            if ($status.Contains($Source) -and ($Command -eq 'InspectExternal' -or $status.EndsWith('诊断完成'))) { break }
            if ($child.HasExited -or $status.EndsWith('未完成')) { throw "Failed to inspect: $Command" }
            Start-Sleep -Milliseconds 40
        } while ($timer.Elapsed.TotalSeconds -lt 15)
        if (!$status.Contains($Source)) { throw "Wrong source for $Command" }
        if ($Command -ne 'InspectExternal' -and (!$status.EndsWith('诊断完成') -or !$status.Contains($book.Name))) { throw 'Wrong workbook or timeout' }
        if ($Command -eq 'InspectSnapshot' -and $null -ne $snapshots) {
            $new = @(Get-ChildItem -LiteralPath $snapshotDir -File | Where-Object Name -NotIn $snapshots)
            if ($new.Count -ne 1) { throw 'Expected one snapshot lease' }
            $snapshot = $new[0].FullName
            if ($new[0].Extension -eq '.xlsx') {
                $stream = [IO.File]::Open($snapshot, 'Open', 'Read', [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
                try {
                    $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read)
                    try {
                        $reader = [IO.StreamReader]::new($zip.GetEntry('xl/sharedStrings.xml').Open())
                        try {
                            if (!$reader.ReadToEnd().Contains('xlfix-dirty')) { throw 'Missing edits in snapshot' }
                        } finally { $reader.Dispose() }
                    } finally { $zip.Dispose() }
                } finally { $stream.Dispose() }
            }
        }
        if ($CloseHost) {
            $script:book.Close($false)
            $script:book = $null
            $script:obj = $null
            $script:entry = $null
            $script:app.Quit()
            $script:app = $null
        }
        if ($Export) { Test-ExportCopy $child $Command $snapshot }
        Write-Output "$Callback callback=$callbackMs ms window=$opened ms status=$status"
    } finally {
        if ($child -and !$child.HasExited -and $child.MainWindowHandle -ne [IntPtr]::Zero) {
            if (!$child.CloseMainWindow() -or !$child.WaitForExit(5000)) { throw 'Diagnostic window did not close' }
        }
    }

    if ($snapshot -and (Test-Path -LiteralPath $snapshot)) { throw 'Snapshot was not deleted' }
}

if ($InstalledDir) {
    $bin = (Resolve-Path -LiteralPath $InstalledDir).Path
    if (!$Isolated) {
        $server = Get-Item -LiteralPath 'HKCU:\Software\Classes\CLSID\{A28AAFC0-9F8B-484A-A9AE-C51C60CC6484}\InprocServer32'
        if ($server.GetValue('') -ne (Join-Path $bin 'xlfix_excel.dll')) { throw 'Unexpected COM installation' }
    }
} else {
    $bin = "$PSScriptRoot/target/release"
}
$desktop = [IO.Path]::GetFullPath("$bin/xlfix_desktop.exe")
$snapshotDir = "$env:LOCALAPPDATA/xlfix/Snapshots"
$snapshots = @(Get-ChildItem -LiteralPath $snapshotDir -File -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)
$existing = @(Get-Process -Name EXCEL -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
$app = New-Object -ComObject Excel.Application
[uint32]$excelId = 0
[void][ClientWindow]::GetWindowThreadProcessId([IntPtr]$app.Hwnd, [ref]$excelId)
if (!$excelId -or $excelId -in $existing -or $app.Visible -or $app.Workbooks.Count) {
    throw 'Expected a private, empty Excel instance'
}
$registered = $false
$entry = $null
$isolatedInstance = $null
$book = $null
try {
    $app.AutomationSecurity = 3
    $app.EnableEvents = $false
    $app.DisplayAlerts = $false
    if ($Isolated) {
        $isolatedInstance = [IsolatedAddin]::Connect((Resolve-Path -LiteralPath "$bin/xlfix_excel.dll").Path, $app.PSObject.BaseObject)
        $obj = $isolatedInstance
    } else {
        if (!$InstalledDir) {
            & "$PSScriptRoot/addin.ps1" -Action Register -ManualLoad
            $registered = $true
            $app.COMAddIns.Update()
        }
        $entry = $app.COMAddIns.Item('xlfix.Excel')
        if ($registered) { $entry.Connect = $true }
        if (!$entry.Connect) { throw 'Excel did not connect' }
        $obj = $entry.Object
    }
    if ($null -eq $obj) { throw 'Missing automation object' }
    [xml]$xml = $obj.GetType().InvokeMember('GetCustomUI',[Reflection.BindingFlags]::InvokeMethod,$null,$obj,@('Microsoft.Excel.Workbook'))
    $tabs = $xml.GetElementsByTagName('tab')
    $buttons = $xml.GetElementsByTagName('button')
    if ($tabs.Count -ne 1 -or $tabs[0].label -cne 'bg' -or $buttons.Count -ne 1 -or
        $buttons[0].label -cne '打开 bg' -or $buttons[0].onAction -ne 'OpenBg') { throw 'Unexpected Ribbon XML' }
    foreach ($round in 1..$ExternalRounds) {
        # The unregistered probe can invoke the declared callback by IDispatch,
        # but the Office Ribbon itself is only exercised in the -Ribbon test.
        $method = if ($Isolated -and $round -eq 1) { $buttons[0].GetAttribute('onAction') } else { 'InspectExternal' }
        Invoke-ClientCommand 'InspectExternal' '外部文件' -Callback $method
    }
    $book = $app.Workbooks.Add()
    $book.Worksheets.Item(1).Range('A1').Value2 = 'xlfix-dirty'
    Invoke-ClientCommand 'InspectSnapshot' '当前编辑快照'
    if ($book.Saved -or $book.Path) { throw 'New workbook was saved' }
    $book.Close($false)
    $book = $null

    foreach ($ext in 'xlsx','xls') {
        $path = Join-Path $PSScriptRoot "target/客户端 测试-$([guid]::NewGuid()).$ext"
        if (Test-Path -LiteralPath $path) { throw 'Scratch path already exists' }
        try {
            $book = $app.Workbooks.Add()
            $book.Worksheets.Item(1).Range('A1').Value2 = 'xlfix-saved'
            $book.SaveAs($path, $(if ($ext -eq 'xlsx') { 51 } else { 56 }))
            $stream = [IO.File]::Open($path,'Open','Read',[IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
            try { $hash = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
            $book.Worksheets.Item(1).Range('A1').Value2 = 'xlfix-dirty'
            if ($Ribbon -and $ext -eq 'xlsx') {
                Add-Type -AssemblyName UIAutomationClient
                Add-Type -AssemblyName UIAutomationTypes
                $app.Visible = $true
                Start-Sleep -Milliseconds 450
                $scope = [System.Windows.Automation.TreeScope]::Descendants
                $elt = [System.Windows.Automation.AutomationElement]
                $root = $elt::FromHandle([IntPtr]$app.Hwnd)
                function Find-ProbeElement([string]$Name) {
                    $condition = [System.Windows.Automation.PropertyCondition]::new($elt::NameProperty,$Name)
                    $root.FindFirst($scope,$condition)
                }
                $tab = Find-ProbeElement 'bg'
                if (!$tab) { throw "Missing Ribbon tab" }
                "tab=$($tab.Current.Name), type=$($tab.Current.ControlType.ProgrammaticName)"
                $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
                Start-Sleep -Milliseconds 400
                $button = Find-ProbeElement '打开 bg'
                if (!$button) { throw 'Missing bg launcher' }
                Invoke-ClientCommand 'InspectExternal' '外部文件' $button
                $app.Visible = $false
            }
            # Workbook sources remain on COMAddIn.Object, independent of the one Ribbon button.
            Invoke-ClientCommand 'InspectSaved' '未包含'
            Invoke-ClientCommand 'InspectSnapshot' '当前编辑快照'
            if ($book.Saved -or $book.FullName -ne $path -or $book.Worksheets.Item(1).Range('A1').Value2 -ne 'xlfix-dirty') {
                throw 'Edit state changed'
            }
            $book.Close($false)
            $book = $null
            if ((Get-FileHash -LiteralPath $path).Hash -ne $hash) { throw 'Original changed' }
        } finally {
            if ($null -ne $book) { $book.Close($false); $book = $null }
            if (Test-Path -LiteralPath $path -PathType Leaf) { Remove-Item -LiteralPath $path }
        }
    }
    if ($Isolated) {
        "Excel $($app.Version).$($app.Build) verified via unregistered DLL and private Application"
    } elseif ($registered) {
        $obj = $null
        $entry.Connect = $false
        if ($entry.Connect -or $null -ne $entry.Object) { throw 'Disconnect failed' }
        $entry.Connect = $true
        if (!$entry.Connect -or $null -eq $entry.Object) { throw 'Reconnect failed' }
        "Excel $($app.Version).$($app.Build) connected, disconnected and reconnected"
    } else {
        "Excel $($app.Version).$($app.Build) auto-loaded installed add-in"
    }
    if ($Export) {
        if (!$Isolated) { $obj = $entry.Object }
        $book = $app.Workbooks.Add()
        $book.Worksheets.Item(1).Range('A1').Value2 = 'xlfix-dirty'
        Invoke-ClientCommand 'InspectSnapshot' '当前编辑快照' -CloseHost
        'Verified snapshot export after Excel.Quit'
    }
} finally {
    try {
        if ($null -ne $book) { $book.Close($false) }
        if ($null -ne $isolatedInstance) { [IsolatedAddin]::Disconnect($isolatedInstance) }
        if ($registered -and $null -ne $entry) { $entry.Connect = $false }
    } finally {
        try { if ($null -ne $app) { $app.Quit() } }
        finally { if ($registered) { & "$PSScriptRoot/addin.ps1" -Action Unregister } }
    }
}
if ($registered -and ((& "$PSScriptRoot/addin.ps1" -Action Status).Registered -contains $true)) { throw 'Registration left behind' }
'COM smoke OK'
