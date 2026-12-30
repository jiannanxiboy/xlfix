param($dir="repaired", $pattern="*", [string]$Timings, [string]$OriginalDir="sample")
$ErrorActionPreference = "Stop"
if ($Timings -and (Test-Path -LiteralPath $Timings)) { throw "Use a new timing file" }
if (!('VerifyExcelWindow' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class VerifyExcelWindow {
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
'@
}

function Invoke-WorkbookCheck($files, $group) {
    $existing = @(Get-Process -Name EXCEL -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
    $x = New-Object -ComObject Excel.Application
    [uint32]$excelId = 0
    [void][VerifyExcelWindow]::GetWindowThreadProcessId([IntPtr]$x.Hwnd, [ref]$excelId)
    if (!$excelId -or $excelId -in $existing -or $x.Visible -or $x.Workbooks.Count) {
        throw "Expected a private, empty Excel instance"
    }
    try {
        $x.AutomationSecurity = 3
        $x.EnableEvents = $false
        $x.DisplayAlerts = $false
        $version = "$($x.Version).$($x.Build)"
        if (!$Timings) { "$($x.Version) $($x.Build)" }
        foreach ($f in $files) {
            if ($Timings) { "opening $group $($f.Name)" } else { "opening $($f.Name)" }
            $book = $null
            $failure = $null
            $timer = [Diagnostics.Stopwatch]::StartNew()
            try {
                $book = $x.Workbooks.Open($f.FullName, 0, $true)
            } catch {
                $failure = $_.Exception.GetBaseException()
            } finally { $timer.Stop() }
            $ms = $timer.ElapsedMilliseconds
            $sheets = $null
            if ($failure) {
                "failed ${ms}ms bytes=$($f.Length) $($failure.Message)"
                # Excel rejects the damaged originals with 0x800A03EC. A COM
                # infrastructure failure must not become a workbook result.
                if ($Timings -and ($group -eq 'output' -or $failure.HResult -ne -2146827284)) {
                    throw $failure
                }
            } else {
                try {
                    if ($Timings -and (!$book.ReadOnly -or $book.RepairMode)) { throw "Unexpected open: $f" }
                    $sheets = $book.Worksheets.Count
                    "ok ${ms}ms bytes=$($f.Length) sheets=$sheets repair=$($book.RepairMode) saved=$($book.Saved) styles=$($book.Styles.Count) names=$($book.Names.Count)"
                } finally { $book.Close($false) }
            }
            if ($Timings) {
                [pscustomobject]@{
                    file=$f.Name; kind=$group; excel=$version; sheets=$sheets
                    open_ms=if (!$failure) { $ms }; error=if ($failure) { $failure.HResult }
                    sha256=(Get-FileHash -LiteralPath $f.FullName).Hash.ToLowerInvariant()
                } | Export-Csv -LiteralPath $Timings -NoTypeInformation -Append
            }
        }
    } finally { $x.Quit() }
}

$files = Get-ChildItem -LiteralPath $dir -Filter $pattern -File |
    Where-Object { $_.Extension -in '.xls','.xlsx' -and !$_.Name.StartsWith('~$') } | Sort-Object Length
if (!$Timings) {
    Invoke-WorkbookCheck $files ''
    return
}
# Compare in separate Excel instances so a failed original cannot affect its copy.
foreach ($file in $files) {
    foreach ($kind in 'input','output') {
        $item = if ($kind -eq 'input') { Get-Item -LiteralPath (Join-Path $OriginalDir $file.Name) } else { $file }
        Invoke-WorkbookCheck $item $kind
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
    }
}
