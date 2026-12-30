# Trusted, local, read-only experiments. Each Open gets a fresh Excel process.
param(
    [string]$Root = (Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'open-cost'),
    [ValidatePattern('^[A-Za-z][A-Za-z0-9_-]*$')][string]$Log = 'base',
    [int[]]$Samples = @(8,11,13,14,15),
    [string[]]$Groups = @('BASE','MANUAL','AUTO'),
    [switch]$Contrast,
    [switch]$Resume,
    [switch]$AllowIdleExcel,
    [switch]$TraceCpu,
    [switch]$Audit,
    [switch]$CheckRows,
    [ValidateRange(1,100)][int]$Rounds = 3,
    [switch]$Calculate,
    [switch]$Full
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Root).Path
if ($Log -in 'books','sheets' -or $Log.StartsWith('changes-')) { throw 'Reserved log name' }
$out = Join-Path $root "$Log.csv"
$done = @{}
$deferred = [Collections.Generic.List[string]]::new()
if (Test-Path -LiteralPath $out) {
    if (!$Resume) { throw "Use a fresh log: $out" }
    foreach ($item in Import-Csv -LiteralPath $out) {
        if (!$item.group -or !$item.round -or !$item.open_ms) { throw "Invalid timing log: $out" }
        $done["$($item.sample)/$($item.group)/$($item.round)"] = $true
    }
}
if (!('ExcelWindow' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ExcelWindow {
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
'@
}
$sheets = @{8=18; 11=48; 13=16; 14=18; 15=12}
if ($TraceCpu) {
    if (!('CpuTrace' -as [type])) { Add-Type -Path "$PSScriptRoot/CpuTrace.cs" }
    $traceDir = (New-Item -ItemType Directory -Path "$root/$Log-trace" -Force).FullName
}
function Get-ExcelCpu([int]$Exclude = 0) {
    $snapshot = @{}
    foreach ($p in Get-Process -Name EXCEL -ErrorAction SilentlyContinue) {
        if ($p.Id -ne $Exclude) { $snapshot[$p.Id] = $p.TotalProcessorTime.TotalMilliseconds }
    }
    return $snapshot
}

# After the timer stops. No edits or saves. Omit business values and worksheet names.
function Write-Layout($app, $book, $sample, $group) {
    if ($sample -eq 13) {
        if ($group -in 'PACK','LOCAL3','BOUND3','CONST3','KEY3') {
            foreach ($i in 6,8,9,10,15) {
                $used = $book.Worksheets.Item($i).UsedRange
                [pscustomobject]@{
                    sample=$sample; group=$group; sheet=$i; used=$used.Address()
                    formulas=$used.SpecialCells(-4123).CountLarge
                } | Export-Csv -LiteralPath "$root/$Log-formulas.csv" -NoTypeInformation -Append
            }
        }
        return
    }
    $indices = switch ($sample) {
        11 { 12; 20..29; 37 }
        15 { 5 }
    }
    foreach ($i in $indices) {
        $ws = $book.Worksheets.Item($i)
        $used = $ws.UsedRange
        $pos = if ($sample -eq 15) { 'A868' } elseif ($i -eq 37) { 'A1' } else { 'A12000' }
        $cell = $ws.Range($pos)
        $check = [ordered]@{
            sample=$sample; group=$group; sheet=$i; used=$used.Address()
            last=$ws.Cells.SpecialCells(11).Address()
            nonempty=$app.WorksheetFunction.CountA($used); point=$pos
            height=$cell.RowHeight; font_size=$cell.Font.Size
            align=$cell.HorizontalAlignment; fill=$cell.Interior.Color
            filter=$null; last_top=$null; h868_align=$null; iw_width=$null; jg_hidden=$null
        }
        if ($sample -eq 15) {
            $check.filter = $ws.AutoFilter.Range.Address()
            $check.last_top = $ws.Range('A64690').Top
            $check.h868_align = $ws.Range('H868').HorizontalAlignment
            $check.iw_width = $ws.Range('IW1').ColumnWidth
            $check.jg_hidden = $ws.Range('JG1').EntireColumn.Hidden
        }
        [pscustomobject]$check | Export-Csv -LiteralPath "$root/$Log-layout.csv" -NoTypeInformation -Append
    }
}

function Write-RowCheck($book, $sample, $group) {
    if ($sample -ne 11) { throw 'Row checks are specific to sample 11' }
    $points = [ordered]@{
        '1'='A6'; '3'='B19','C30'; '4'='E11','C12'; '6'='B19'; '7'='C1','E1','I6'
        '11'='A79'; '13'='B6'; '15'='B6'; '17'='K29'
        '32'='B237','B246','B730'; '33'='A86','A97','A581'; '34'='A59','C80','C564'
        '36'='L5'; '40'='D15','K25'; '41'='D15'; '44'='B4'
    }
    foreach ($pair in $points.GetEnumerator()) {
        $ws = $book.Worksheets.Item([int]$pair.Key)
        foreach ($address in $pair.Value) {
            $cell = $ws.Range($address)
            [pscustomobject]@{
                sample=$sample; group=$group; sheet=$pair.Key; cell=$address
                height=$cell.EntireRow.RowHeight; wrap=$cell.WrapText
                shrink=$cell.ShrinkToFit; hidden=$cell.EntireRow.Hidden
            } | Export-Csv -LiteralPath "$root/$Log-heights.csv" -NoTypeInformation -Append
        }
    }
}

function Measure-Open($sample, $group, $round) {
    $mode = 'native'
    $folder = $group
    if ($group -in 'BASE','MANUAL','AUTO') {
        $folder = 'inputs'
        if ($group -ne 'BASE') { $mode = $group }
    } elseif ($group.StartsWith('WARM_')) {
        $mode = 'AUTO'
        $folder = $group.Substring(5)
    }
    if ($group -eq 'PUBLISHED') {
        $file = Get-Item -LiteralPath "repaired/workbook$sample.xlsx"
    } else {
        $file = Get-Item -LiteralPath "$root/$folder/workbook$sample.xlsx"
    }
    if ('PUBLISHED' -in $Groups -and $group -in 'PUBLISHED','BASE') {
        $expected = Import-Csv -LiteralPath "$root/books.csv" | Where-Object sample -eq $sample
        if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $expected.sha256) {
            throw "Workbook $sample differs from the pinned input"
        }
    }
    $before = Get-ExcelCpu
    if ($before.Count -and !$AllowIdleExcel) { throw "Another Excel instance exists. Resume later with -Resume." }
    $app = New-Object -ComObject Excel.Application
    [uint32]$excelId = 0
    [void][ExcelWindow]::GetWindowThreadProcessId([IntPtr]$app.Hwnd, [ref]$excelId)
    if (!$excelId -or $before.ContainsKey([int]$excelId) -or $app.Workbooks.Count -or $app.Visible) {
        throw 'Expected a private, empty Excel instance'
    }
    $seed = $book = $trace = $null
    try {
        $app.AutomationSecurity = 3
        $app.EnableEvents = $false
        $app.DisplayAlerts = $false
        # The first workbook sets calculation mode. Use the same empty seed on both arms.
        if ($mode -ne 'native') {
            $seed = $app.Workbooks.Add(-4167)
            $app.Calculation = if ($mode -eq 'MANUAL') { -4135 } else { -4105 }
        }
        $proc = Get-Process -Id $excelId
        $timer = [Diagnostics.Stopwatch]::new()
        $other = Get-ExcelCpu $excelId
        if ($TraceCpu) { $trace = [CpuTrace]::new($excelId) }
        $start = [datetime]::UtcNow.ToString('s')
        $cpu = $proc.TotalProcessorTime
        $timer.Start()
        # Omitted CorruptLoad uses xlNormalLoad (no recovery via the object model).
        $book = $app.Workbooks.Open($file.FullName, 0, $true)
        $timer.Stop()
        $proc.Refresh()
        $used = $proc.TotalProcessorTime - $cpu
        if ($TraceCpu) { $trace.Save("$traceDir/$sample-$group-$round.csv") }
        $otherEnd = Get-ExcelCpu $excelId
        $row = [ordered]@{
            sample=$sample; group=$group; round=$round; utc=$start
            bytes=$file.Length; open_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,2)
            cpu_ms=[math]::Round($used.TotalMilliseconds,2)
            private_mib=[math]::Round($proc.PrivateMemorySize64 / 1MB,1)
            other_excel=[math]::Max($other.Count,$otherEnd.Count)
            mode=$app.Calculation; state=$app.CalculationState
            read_only=$book.ReadOnly; saved=$book.Saved
            sheets=$book.Worksheets.Count; active=$book.ActiveSheet.Index
            names=$book.Names.Count; excel="$($app.Version).$($app.Build)"
            excel_calc=$app.CalculationVersion; book_calc=$book.CalculationVersion
            dirty_ms=$null; dirty_state=$null; full_ms=$null; full_state=$null
        }
        if (!$row.read_only -or $row.sheets -ne $sheets[$sample] -or
            ($mode -eq 'MANUAL' -and $row.mode -ne -4135) -or ($mode -eq 'AUTO' -and $row.mode -ne -4105)) {
            throw "Unexpected open: $sample $group"
        }
        if ($row.other_excel) {
            # Read process counters only. Never connect to a different workbook or quit another instance.
            $stable = $other.Count -eq $otherEnd.Count
            $background = 0.0
            foreach ($id in $other.Keys) {
                if (!$otherEnd.ContainsKey($id)) { $stable = $false; break }
                $background += $otherEnd[$id] - $other[$id]
            }
            if (!$AllowIdleExcel -or !$stable -or $background -lt 0 -or $background -gt $row.open_ms * 0.05) {
                [pscustomobject]$row | Export-Csv -LiteralPath "$root/$Log-overlap.csv" -NoTypeInformation -Append
                $deferred.Add("$sample/$group/$round")
                Write-Warning "Other Excel activity. Deferred $sample/$group/$round."
                return $proc
            }
            [pscustomobject]@{
                sample=$sample; group=$group; round=$round; other_cpu_ms=$background
            } | Export-Csv -LiteralPath "$root/$Log-ambient.csv" -NoTypeInformation -Append
        }
        if ($Audit -and $round -eq 1) { Write-Layout $app $book $sample $group }
        if ($CheckRows -and $round -eq 1) { Write-RowCheck $book $sample $group }
        if ($Calculate) {
            $timer.Restart()
            $app.Calculate()
            $timer.Stop()
            $row.dirty_ms = [math]::Round($timer.Elapsed.TotalMilliseconds,2)
            $row.dirty_state = $app.CalculationState
        }
        if ($Full) {
            if ($sample -eq 11) { $errors = $book.Worksheets.Item(37).UsedRange.SpecialCells(-4123,16).CountLarge }
            $timer.Restart()
            $app.CalculateFull()
            $timer.Stop()
            $row.full_ms = [math]::Round($timer.Elapsed.TotalMilliseconds,2)
            $row.full_state = $app.CalculationState
            if ($sample -eq 11) {
                [pscustomobject]@{
                    sample=11; group=$group; round=$round; sheet=37; before=$errors
                    after=$book.Worksheets.Item(37).UsedRange.SpecialCells(-4123,16).CountLarge
                } | Export-Csv -LiteralPath "$root/$Log-errors.csv" -NoTypeInformation -Append
            }
        }
        [pscustomobject]$row | Export-Csv -LiteralPath $out -NoTypeInformation -Append
        Write-Host "$round $sample $group $($row.open_ms) ms cpu=$($row.cpu_ms) other=$($row.other_excel) state=$($row.state) dirty=$($row.dirty_ms) full=$($row.full_ms)"
        return $proc
    } finally {
        try {
            if ($null -ne $trace) { $trace.Dispose() }
            if ($null -ne $book) { $book.Close($false) }
            if ($null -ne $seed) { $seed.Close($false) }
        } finally {
            $app.Quit()
            foreach ($obj in $book, $seed, $app) {
                if ($null -ne $obj) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($obj) }
            }
        }
    }
}

# Each list has its own unmodified control. Repacked probes use PACK, CLI probes use CURRENT.
$wide = 'CURRENT','BOTH','UNUSED','DEAD','PACK','TEXT','ARRAY','BROKEN','SLIM','LINKROWS',
        'BLANKS','NOCHAIN','CACHE','EMPTY','BASE'
$cases = @{
    8=$wide
    14=$wide
    11=@('BASE','CURRENT','DEAD','UNUSED','BOTH','PACK','CACHE','NO12','NO37','BLANKS','EMPTY','SLIM','LINKROWS')
    13=@('BASE','PACK','NOCHAIN','CACHE','NO3','NO10_15','LOCAL3','BOUND3','REST','EMPTY')
    15=@('PACK','TAIL5','BLANKS','NOCHAIN','CACHE','EMPTY','LINKROWS','SLIM','UNUSED','CURRENT','BASE')
}
# Rotate the sample and group that go first. Reverse the direction on even rounds.
for ($r = 1; $r -le $Rounds; $r++) {
    for ($j = 0; $j -lt $Samples.Count; $j++) {
        $s = $Samples[($j+$r-1) % $Samples.Count]
        $order = if ($Contrast) { $cases[$s] } else { ,$Groups }
        for ($k = 0; $k -lt $order.Count; $k++) {
            $offset = if ($r % 2) { $k } else { $order.Count-1-$k }
            $g = $order[($offset+$j+[int][math]::Floor(($r-1)/2)) % $order.Count]
            if ($done["$s/$g/$r"]) { continue }
            $instance = Measure-Open $s $g $r
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
            if (!$instance.WaitForExit(10000)) {
                [GC]::Collect()
                [GC]::WaitForPendingFinalizers()
                if (!$instance.WaitForExit(50000)) { throw "Excel PID $($instance.Id) has not exited" }
            }
            $instance.Dispose()
        }
    }
}
if ($deferred.Count) { throw "Re-run with -Resume to complete $($deferred.Count) deferred trials." }
