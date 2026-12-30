# Helpers for smoke.ps1 -Export. Address only the specific companion and its own picker.
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
if (!('XlfixPicker' -as [type])) {
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class XlfixPicker {
    [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,int msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string l);
}
'@
}

function Invoke-WorkbookPicker($Process, [string]$FileName, [switch]$Open) {
    $hwnd = $Process.MainWindowHandle
    $element = [System.Windows.Automation.AutomationElement]
    $scope = [System.Windows.Automation.TreeScope]::Descendants
    $buttons = if ($Open) {
        # Some UIA clients expose Win32 push buttons as a generic pane.
        [System.Windows.Automation.PropertyCondition]::new($element::ClassNameProperty, 'Button')
    } else {
        [System.Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    }
    $caption = if ($Open) { '^选择文件$' } else { '^生成(原样)?副本$' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 80
        $button = $element::FromHandle($hwnd).FindAll($scope,$buttons) |
            Where-Object { $_.Current.Name -match $caption } | Select-Object -First 1
    } until ($button -or $watch.Elapsed.TotalSeconds -gt 8)
    if (!$button) { throw "No client button for $caption" }
    if ($Open) {
        if ($button.Current.ProcessId -ne $Process.Id -or !$button.Current.NativeWindowHandle) { throw 'Unexpected button owner' }
        if (![XlfixPicker]::PostMessage($button.Current.NativeWindowHandle,245,0,0)) { throw 'BM_CLICK failed' }
    } else {
        $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
    $dialog = [IntPtr]::Zero
    try {
        $edit = $null
        $class = [System.Windows.Automation.PropertyCondition]::new($element::ClassNameProperty,'Edit')
        do {
            Start-Sleep -Milliseconds 100
            $dialog = [XlfixPicker]::GetLastActivePopup($hwnd)
            if ($dialog -and $dialog -ne $hwnd) {
                $picker = $element::FromHandle($dialog)
                if ($picker.Current.ProcessId -ne $Process.Id) { throw 'Unexpected dialog owner' }
                $edit = $picker.FindAll($scope,$class) | Where-Object {
                    $_.Current.AutomationId -in '1148','1152','1001' -and $_.Current.NativeWindowHandle
                } | Select-Object -First 1
            }
        } until ($edit -or $watch.Elapsed.TotalSeconds -gt 12)
        if (!$edit) { throw 'Missing file name edit' }
        if ([XlfixPicker]::SendMessage($edit.Current.NativeWindowHandle,12,0,$FileName) -eq [IntPtr]::Zero) { throw 'WM_SETTEXT failed' }
        [void][XlfixPicker]::PostMessage($dialog,273,1,0)
        $expected = if ($Open) { '诊断完成' } else { '已另存' }
        do {
            Start-Sleep -Milliseconds 80
            $Process.Refresh()
            if ($Process.HasExited -or $Process.MainWindowTitle.EndsWith('未完成')) { throw 'Client operation failed' }
        } until ($Process.MainWindowTitle.EndsWith($expected) -or $watch.Elapsed.TotalSeconds -gt 20)
        if (!$Process.MainWindowTitle.EndsWith($expected)) { throw "Did not reach $expected" }
    } finally {
        if ($dialog -and $dialog -ne $hwnd -and [XlfixPicker]::GetLastActivePopup($hwnd) -eq $dialog) {
            [void][XlfixPicker]::PostMessage($dialog,16,0,0)
        }
    }
}

function Test-ExportCopy($Process, [string]$Command, [string]$SnapshotFile) {
    if ($Command -eq 'InspectExternal') {
        $inputFile = (Get-Item -LiteralPath "$PSScriptRoot/../../sample/workbook1.xlsx").FullName
        $record = Import-Csv "$PSScriptRoot/../../docs/repaired.csv" | Where-Object file -eq workbook1.xlsx
        if ((Get-FileHash -LiteralPath $inputFile).Hash -ne $record.sample_sha256) { throw 'Unexpected fixture' }
        Invoke-WorkbookPicker $Process $inputFile -Open
        $expectedHash = $record.output_sha256
    } else {
        $inputFile = if ($SnapshotFile) { $SnapshotFile } else { $book.FullName }
        $stream = [IO.File]::Open($inputFile,'Open','Read',[IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
        try { $expectedHash = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
    }
    $destination = Join-Path $PSScriptRoot "target/导出 $([guid]::NewGuid())$([IO.Path]::GetExtension($inputFile))"
    if (Test-Path -LiteralPath $destination) { throw 'Unexpected existing output' }
    $other = $null
    try {
        if ($Command -ne 'InspectExternal' -and $null -ne $app -and $app.Workbooks.Count) {
            $other = $app.Workbooks.Add()
            $other.Worksheets.Item(1).Range('A1').Value2 = 'unrelated'
        }
        Invoke-WorkbookPicker $Process $destination
        if ((Get-FileHash -LiteralPath $destination).Hash -ne $expectedHash) { throw "Wrong exported bytes for $Command" }
        if ($Command -eq 'InspectExternal' -and (Get-FileHash -LiteralPath $inputFile).Hash -ne $record.sample_sha256) { throw 'Fixture changed' }
        "Verified $Command output"
    } finally {
        if ($null -ne $other) { $other.Close($false) }
        if (Test-Path -LiteralPath $destination -PathType Leaf) { Remove-Item -LiteralPath $destination }
    }
}
