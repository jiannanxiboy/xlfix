# PowerShell 7, Windows desktop Excel, trusted local fixtures only. No add-in registration.
param([ValidateRange(1, 20)][int]$Rounds = 3)
$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath "$PSScriptRoot/../..").FullName
$manifest = Import-Csv -LiteralPath "$root/docs/repaired.csv"
$exe = "$root/target/release/xlfix.exe"
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Build xlfix --release first' }
if (!('SnapshotWindow' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SnapshotWindow {
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
'@
}

function Get-PlanSummary([string]$File) {
    $data = & $exe client inspect $File 2>$null | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'v0.2 rejected input' }
    ($data.optimize.actions | ForEach-Object { "$($_.rule)=$($_.count)" }) -join ','
}

$existing = @(Get-Process -Name EXCEL -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
$app = New-Object -ComObject Excel.Application
[uint32]$excelId = 0
[void][SnapshotWindow]::GetWindowThreadProcessId([IntPtr]$app.Hwnd, [ref]$excelId)
if (!$excelId -or $excelId -in $existing -or $app.Visible -or $app.Workbooks.Count) {
    throw 'Expected a private, empty Excel instance'
}
try {
    $app.AutomationSecurity = 3
    $app.EnableEvents = $false
    $app.DisplayAlerts = $false
    foreach ($number in 10, 15, 8) {
        $name = "workbook$number.xlsx"
        $source = "$root/sample/$name"
        $row = @($manifest | Where-Object file -eq $name)
        if ($row.Count -ne 1 -or (Get-FileHash -LiteralPath $source).Hash -ne $row[0].sample_sha256) {
            throw "Unexpected sample $number"
        }
        $original = Get-PlanSummary $source
        $book = $app.Workbooks.Open($source, 0, $true)
        try {
            if ($book.RepairMode -or !$book.ReadOnly) { throw 'Unexpected workbook state' }
            $path = $book.FullName
            $saved = $book.Saved
            foreach ($round in 1..$Rounds) {
                $copy = Join-Path $root "target/snapshot-$([guid]::NewGuid()).xlsx"
                if (Test-Path -LiteralPath $copy) { throw 'Unexpected existing snapshot' }
                try {
                    $timer = [Diagnostics.Stopwatch]::StartNew()
                    $book.SaveCopyAs($copy)
                    $timer.Stop()
                    if ($book.FullName -ne $path -or $book.Saved -ne $saved -or !$book.ReadOnly) {
                        throw 'Workbook state changed'
                    }
                    [pscustomobject]@{
                        excel = "$($app.Version).$($app.Build)"
                        sample = $number
                        round = $round
                        saved = $saved
                        save_ms = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
                        bytes = (Get-Item -LiteralPath $copy).Length
                        same_bytes = (Get-FileHash -LiteralPath $copy).Hash -eq $row[0].sample_sha256
                        original_plan = $original
                        snapshot_plan = Get-PlanSummary $copy
                    }
                } finally {
                    if (Test-Path -LiteralPath $copy -PathType Leaf) { Remove-Item -LiteralPath $copy }
                }
            }
        } finally {
            $book.Close($false)
        }
    }
} finally {
    $app.Quit()
}
