# Run from the repository root with trusted samples and a release build.
param([string]$Root = (Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'rule-scores'), [switch]$BlanksOnly, [string]$Previous, [string]$Current='repaired')
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path 'target/release/xlfix.exe').Path
$root = (New-Item -ItemType Directory -Path $Root).FullName

function Measure-Variant($sample, $group, $file, $round) {
    $excel = New-Object -ComObject Excel.Application
    if ($excel.Workbooks.Count) { throw 'Expected an empty Excel instance' }
    try {
        $excel.AutomationSecurity = 3
        $excel.EnableEvents = $false
        $excel.DisplayAlerts = $false
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $book = $excel.Workbooks.Open($file.FullName, 0, $true)
        $open = $timer.ElapsedMilliseconds
        try {
            if ($book.RepairMode -or !$book.ReadOnly) { throw "Unexpected open: $file" }
            $row = [ordered]@{
                sample=$sample; group=$group; round=$round; bytes=$file.Length
                open_ms=$open; excel="$($excel.Version).$($excel.Build)"
                mode=$excel.Calculation; state=$excel.CalculationState
                counta_ms=$null; nonempty=$null
            }
            $sheets = switch ("$sample/$group") {
                { $_ -in '8/default','8/blank-styles','8/old','8/new','14/old','14/new' } { 8,13 }
                { $_ -in '15/old','15/new','15/default','15/blank-styles' } { 5,12 }
            }
            if ($sheets) {
                $row.counta_ms = 0
                $counts = foreach ($index in $sheets) {
                    $range = $book.Worksheets.Item($index).UsedRange
                    $timer.Restart()
                    for ($i = 0; $i -lt 10; $i++) {
                        $n = $excel.WorksheetFunction.CountA($range)
                    }
                    $row.counta_ms += $timer.Elapsed.TotalMilliseconds
                    $n
                }
                $row.counta_ms = [math]::Round($row.counta_ms, 2)
                $row.nonempty = $counts -join '+'
            }
            [pscustomobject]$row | Export-Csv "$root/timings.csv" -NoTypeInformation -Append
            Write-Output "$sample $group $round $open ms"
        } finally { $book.Close($false) }
    } finally { $excel.Quit() }
}

# Compare only the three files affected by the change in blank policy.
# Sample 15 has no other default action. Its original is the scoring control.
if ($Previous) {
    foreach ($i in 15,8,14) {
        $files = [ordered]@{new=$Current; old=$Previous}
        if ($i -eq 15) { $files['default']='sample' }
        $order = @($files.Keys)
        foreach ($round in 1..3) {
            foreach ($key in $order) {
                $file = Get-Item -LiteralPath (Join-Path $files[$key] "workbook$i.xlsx")
                Measure-Variant $i $key $file $round
                [GC]::Collect()
                [GC]::WaitForPendingFinalizers()
            }
            [array]::Reverse($order)
        }
    }
    return
}

# Samples 8 and 14 share the same worksheet data. Time the layout once.
foreach ($sample in 12,8,15,11,7,10,9,1,2,3,4,5,6,13,14) {
    if ($BlanksOnly -and $sample -notin 8,15) { continue }
    $extension = if ($sample -in 5,12) { 'xls' } else { 'xlsx' }
    $source = Get-Item "sample/workbook$sample.$extension"
    # Keep the original controls fixed even when a rule crosses the score threshold.
    $additions = if ($source.Extension -eq '.xls') { 'normal-view' } else { 'blank-styles','unused-names' }
    $all = if ($source.Extension -eq '.xls') { $additions } else { $additions + @('dead-names','compact-links') }
    $plan = & $exe plan $source.FullName optimize --include ($all -join ',') 2> "$root/$sample.log" | ConvertFrom-Json
    if ($LASTEXITCODE) { throw "Plan failed: $sample" }
    $actions = $plan.actions
    $rules = @($actions | Where-Object scope -EQ optimize | Select-Object -ExpandProperty rule -Unique)
    if (!$rules.Count -or $sample -eq 14) { continue }
    if ($BlanksOnly) { if ('blank-styles' -notin $rules) { throw 'No eligible blank styles' }; $rules = @('blank-styles') }
    $files = [ordered]@{}
    foreach ($group in @('default') + $rules) {
        # "default" denotes the 2026-12-18 baseline, independent of today's CLI defaults.
        $plan.actions = @($actions | Where-Object {
            if ($_.rule -in $additions) { $_.rule -eq $group } else { $_.rule -ne $group }
        })
        $label = if ($group -eq 'default' -or $group -in $additions) { $group } else { "no-$group" }
        $path = "$root/$sample-$label"
        $plan | ConvertTo-Json -Depth 10 | Set-Content "$path.json" -Encoding utf8
        $out = "$path$($source.Extension)"
        & $exe apply $source.FullName "$path.json" $out 2>> "$root/$sample.log" | Out-Null
        if ($LASTEXITCODE) { throw "Apply failed: $path" }
        $files[$label] = Get-Item $out
    }
    $order = @($files.Keys)
    foreach ($round in 1..3) {
        foreach ($group in $order) {
            Measure-Variant $sample $group $files[$group] $round
            # Release the previous instance's COM wrappers before starting the next one.
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
        }
        [array]::Reverse($order)
    }
}
