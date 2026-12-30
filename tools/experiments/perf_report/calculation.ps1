# Research only. Never called by either HTML page or by the repair engine.
# Run on local copies pinned by calculation.py. Never attach to another instance.
param(
    [Parameter(Mandatory)][string]$Root,
    [ValidateSet('full','touch','automatic','area','sheet','focus','control','prime','cached','contrast','search','setting')][string]$Study='full',
    [ValidateRange(1,12)][int]$Rounds=3,
    [int[]]$Only=@(),
    [switch]$AllowIdleExcel,
    [switch]$Resume
)
$ErrorActionPreference='Stop'
$Root=(Resolve-Path -LiteralPath $Root).Path
$manifest=if($Study -eq 'prime'){'control'}else{$Study}
$cases=@(Get-Content -Raw -Encoding utf8 -LiteralPath "$Root/$manifest.json" | ConvertFrom-Json | ForEach-Object { $_ })
if($Study -eq 'setting' -and $Rounds -ne 1){throw 'State probe only. Use -Rounds 1'}
if($Study -eq 'prime') {
    if($Rounds -ne 1){throw 'Priming only applies once to generated controls'}
    [void][System.IO.Directory]::CreateDirectory("$Root/copies/cached")
}
$log="$Root/$Study.csv"
$done=@{}
if(Test-Path -LiteralPath $log) {
    if(!$Resume) { throw "Use -Resume for $log" }
    foreach($r in Import-Csv -LiteralPath $log) {
        if(($r.state -ne '0' -and $Study -ne 'setting') -or $r.read_only -ne 'True' -or !$r.sha) {throw 'Unusable trial'}
        $done["$($r.sha)/$($r.round)"]=$true
    }
}
if(!('CalculationWindow' -as [type])){
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class CalculationWindow {
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
'@
}

if(!('CalculationActivity' -as [type])){
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class CalculationActivity {
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
    public static double BusyMs() {
        long i, k, u;
        if (!GetSystemTimes(out i, out k, out u)) throw new System.ComponentModel.Win32Exception();
        return (k + u - i) / 10000.0;
    }
}
'@
}

function Get-OtherExcelCpu([int]$Exclude=0) {
    $snapshot=@{}
    foreach($p in Get-Process -Name EXCEL -ErrorAction SilentlyContinue) {
        if($p.Id -ne $Exclude){$snapshot[$p.Id]=$p.TotalProcessorTime.TotalMilliseconds}
    }
    return $snapshot
}

function Test-QuietExcel($Before,$After,$Duration) {
    if($Before.Count -ne $After.Count){return $false}
    $time=0.0
    foreach($id in $Before.Keys) {
        if(!$After.ContainsKey($id)){return $false}
        $time+=$After[$id]-$Before[$id]
    }
    return ($time -ge 0 -and $time -le 0.05*$Duration)
}

function Invoke-LocalProbes($App,$Book,$Case,$Round) {
    # Separate writing from smart recalculation even in auto-mode workbooks.
    # Every mutation is in memory in a disposable read-only copy. No save.
    if($Study -in 'control','cached','contrast','search') {
        if($App.Calculation -ne -4105 -or $App.CalculationVersion -ne $Book.CalculationVersion){
            throw 'Synthetic input requires matched automatic calculation'
        }
        $App.Calculate()
    } elseif($Study -eq 'automatic'){
        # Leave the workbook's actual calculation mode intact. Hold the
        # starting conditions constant with the paired manual experiment.
        if($App.Calculation -ne -4105){throw 'Expected automatic calculation'}
        $App.CalculateFull()
    } else {
        $App.Calculation=-4135
        if($Study -eq 'area'){$App.Calculate()}else{$App.CalculateFull()}
    }
    if($App.CalculationState -ne 0){throw 'Pending before probe'}
    $probes=@($Case.probes)
    $observations=@()
    $timer=[Diagnostics.Stopwatch]::new()
    for($j=0;$j -lt $probes.Count;$j++) {
        $a=if($Round%2){$j}else{$probes.Count-1-$j}
        $probe=$probes[($a+[int][math]::Floor(($Round-1)/2))%$probes.Count]
        if($probe.index -lt 1 -or $probe.index -gt $Book.Worksheets.Count -or
           ($Study -ne 'sheet' -and $probe.addr -notmatch '^[A-Z]{1,3}[1-9][0-9]{0,6}(:[A-Z]{1,3}[1-9][0-9]{0,6})?$')){
            throw 'Invalid coordinates'
        }
        $sheet=$Book.Worksheets.Item([int]$probe.index)
        if($Study -eq 'sheet') {
            $cell=$sheet.UsedRange.SpecialCells(-4123)
        } else {
            $cell=$sheet.Range($probe.addr)
        }
        $r=[ordered]@{sheet=$probe.index;address=$probe.addr}
        $timer.Restart()
        $App.Calculate()
        $timer.Stop()
        $r.idle_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
        if($Study -eq 'sheet') {
            $r.count=$cell.Count
            [void]$cell.Dirty()
            $r.pending=$App.CalculationState
            $timer.Restart()
            [void]$sheet.Calculate()
            $timer.Stop()
            $r.calc_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
            $App.Calculate()
        } elseif($Study -eq 'area' -or ($Study -eq 'focus' -and $probe.addr.Contains(':'))) {
            if($cell.Count -lt 2){throw 'Expected a range'}
            $r.count=$cell.SpecialCells(-4123).Count
            $timer.Restart()
            [void]$cell.Calculate()
            $timer.Stop()
            $r.calc_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
            $App.Calculate()
        } else {
            if($cell.Count -ne 1 -or $cell.HasFormula -or $cell.HasArray -or
               $cell.MergeCells -or $sheet.ProtectContents){throw "Expected a plain input $($Case.id) / $($probe.index) / $($probe.addr)"}
            $old=$cell.Value2
            if($old -is [double]){
                $change=$old+1.0
                $undo=$old
            } elseif($old -is [string]){
                $change="'diagnostic_probe"
                $undo="'"+$old
            } else {
                throw "Unsupported input $($Case.id) / $($probe.index) / $($probe.addr)"
            }
            try {
                $timer.Restart()
                # Avoid PowerShell's COM adapter caching a String setter
                # after the first text input. Use numeric VARIANTs as-is.
                [void]$cell.GetType().InvokeMember('Value2',[Reflection.BindingFlags]::SetProperty,$null,$cell,@($change))
                $timer.Stop()
                $r.write_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
                if($old -ceq $cell.Value2 -or $cell.HasFormula){throw 'Edit failed'}
                $r.pending=$App.CalculationState
                $timer.Restart()
                $App.Calculate()
                $timer.Stop()
                $r.calc_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
                if($App.CalculationState -ne 0){throw 'Pending after edit'}
            } finally {
                $timer.Restart()
                [void]$cell.GetType().InvokeMember('Value2',[Reflection.BindingFlags]::SetProperty,$null,$cell,@($undo))
                $timer.Stop()
                $r.undo_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
                $timer.Restart()
                $App.Calculate()
                $timer.Stop()
                $r.restore_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
                if($old -cne $cell.Value2 -or $cell.HasFormula -or $old.GetType() -ne $cell.Value2.GetType()){throw 'Restore failed'}
            }
        }
        if($App.CalculationState -ne 0){throw 'Pending after probe'}
        $observations+=[pscustomobject]$r
        Write-Host "$Study $($Case.id) #$($probe.index) $($probe.addr) = $($r.calc_ms) ms"
        foreach($obj in $cell,$sheet){[void][Runtime.InteropServices.Marshal]::ReleaseComObject($obj)}
    }
    return (ConvertTo-Json -InputObject $observations -Compress)
}

function Measure-CalculationCase($Case,$Round) {
    if($Case.file -notmatch '^workbook[0-9]+\.xlsx?$' -or $Case.side -notin 'input','output','control','cached','nochain','forced','always','search'){
        throw 'Expected a pinned project fixture'
    }
    $p=Get-Item -LiteralPath "$Root/copies/$($Case.side)/$($Case.file)"
    if((Get-FileHash -LiteralPath $p.FullName).Hash -ne $Case.sha){throw 'Input changed before trial'}
    if($Study -in 'prime','control','cached','contrast','search','setting') {
        $expected=if($Study -eq 'contrast'){'nochain','forced'}
                  elseif($Study -eq 'setting'){'always'}
                  elseif($Study -in 'cached','search'){$Study}
                  else{'control'}
        if($Case.side -notin $expected -or $Case.file -notmatch '^workbook1(1[123789]|2[1234])\.xlsx$' -or $Case.sheets -ne 4){
            throw 'Only generated calculation controls are permitted'
        }
    } else {
        if($Case.side -notin 'input','output'){throw 'Not a pinned sample'}
        $pins=Import-Csv -LiteralPath 'docs/repaired.csv' | Where-Object file -eq $Case.file
        $pin=if($Case.side -eq 'input'){$pins.sample_sha256}else{$pins.output_sha256}
        if($pin -ne $Case.sha){throw 'Unexpected input'}
    }
    $before=Get-OtherExcelCpu
    if($before.Count -and !$AllowIdleExcel){throw 'Excel already open'}
    $app=New-Object -ComObject Excel.Application
    [uint32]$excelId=0
    [void][CalculationWindow]::GetWindowThreadProcessId([IntPtr]$app.Hwnd,[ref]$excelId)
    if(!$excelId -or $before.ContainsKey([int]$excelId) -or $app.Visible -or $app.Workbooks.Count){
        throw 'Expected a private, empty Excel instance'
    }
    $book=$null
    $proc=Get-Process -Id $excelId
    $row=[ordered]@{sample=$Case.id;side=$Case.side;sha=$Case.sha;round=$Round;utc=[datetime]::UtcNow.ToString('s')}
    try {
        $app.AutomationSecurity=3
        $app.EnableEvents=$false
        $app.DisplayAlerts=$false
        $app.ScreenUpdating=$false
        $timer=[Diagnostics.Stopwatch]::new()
        $cpuBefore=[CalculationActivity]::BusyMs()-$proc.TotalProcessorTime.TotalMilliseconds
        $elapsed=[Diagnostics.Stopwatch]::StartNew()
        $timer.Start()
        $book=$app.Workbooks.Open($p.FullName,0,$true)
        $timer.Stop()
        $row.open_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
        $row.read_only=$book.ReadOnly
        $row.sheets=$book.Worksheets.Count
        $row.mode=$app.Calculation
        $row.version="$($app.Version).$($app.Build)"
        $row.open_state=$app.CalculationState
        if($Case.side -eq 'always' -and !$book.ForceFullCalculation){throw 'Expected forced full calculation'}
        if(!$row.read_only -or $row.sheets -ne $Case.sheets -or $app.Workbooks.Count -ne 1){
            throw 'Unexpected Excel state'
        }
        # Only a newly generated, connection-free test fixture is ever saved.
        # Leave its source and every user workbook untouched.
        if($Study -eq 'prime'){
            $dst=[IO.Path]::GetFullPath("$Root/copies/cached/$($Case.file)")
            if((Test-Path -LiteralPath $dst) -or $book.HasVBProject -or $book.Connections.Count -or
               $book.LinkSources(1) -or $book.LinkSources(2)){throw 'Expected a new, independent synthetic target'}
            $app.Calculate()
            if($app.CalculationState -ne 0){throw 'Pending before priming'}
            $book.SaveCopyAs($dst)
            $row.saved_sha=(Get-FileHash -LiteralPath $dst).Hash.ToLowerInvariant()
        }
        if($Study -eq 'setting') {
            # Observe state only. A forced workbook may always report pending.
            $app.CalculateFull()
            $row.after_full=$app.CalculationState
            $app.Calculate()
            $row.after_smart=$app.CalculationState
            Write-Host "State after CalculateFull and Calculate: $($row.after_full) -> $($row.after_smart)"
        }
        if($Study -in 'full','control','cached','contrast','search') {
            $timer.Restart()
            $app.CalculateFull()
            $timer.Stop()
            $row.full_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
            if($app.CalculationState -ne 0){throw 'Full calculation incomplete'}
            if($Study -eq 'search'){
                $expectedTotal=if($Case.name -eq 'search-hits'){33280}else{0}
                if($app.WorksheetFunction.Sum($book.Worksheets.Item(1).Range('B1:B1024')) -ne $expectedTotal){
                    throw 'Unexpected lookup values after full calculation'
                }
            }
            $timer.Restart()
            $app.Calculate()
            $timer.Stop()
            $row.idle_ms=[math]::Round($timer.Elapsed.TotalMilliseconds,3)
        }
        if($Study -in 'touch','automatic','area','sheet','focus','control','cached','contrast','search') {
            $row.results=Invoke-LocalProbes $app $book $Case $Round
            if($row.results -isnot [string] -or @($row.results|ConvertFrom-Json).Count -ne $Case.probes.Count){
                throw 'Missing probe results'
            }
        }
        $row.state=$app.CalculationState
        if($row.state -ne 0 -and $Study -ne 'setting'){throw 'Calculation incomplete'}
        $elapsed.Stop()
        $proc.Refresh()
        $other=([CalculationActivity]::BusyMs()-$proc.TotalProcessorTime.TotalMilliseconds-$cpuBefore)/$elapsed.Elapsed.TotalMilliseconds
        # A desktop baseline can consume a few cores including the shell
        # and compositor. Reject windows over a third of total CPU capacity.
        $busy=$other -gt [math]::Max(1.0,[Environment]::ProcessorCount/3.0)
        if($busy){ Write-Host "Other work used $other cores, excluding this run" }
        $row.quiet=Test-QuietExcel $before (Get-OtherExcelCpu $excelId) $elapsed.Elapsed.TotalMilliseconds
        Write-Host "$Study $($Case.side) $($Case.id) round=$Round open=$($row.open_ms) full=$($row.full_ms) idle=$($row.idle_ms) quiet=$($row.quiet)"
    } finally {
        try { if($null -ne $book){$book.Close($false)} }
        finally {
            $app.Quit()
            foreach($obj in $book,$app) {
                if($null -ne $obj){[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($obj)}
            }
        }
    }
    if((Get-FileHash -LiteralPath $p.FullName).Hash -ne $Case.sha){throw 'Trial changed input'}
    $dest=if($Study -in 'prime','setting'){$log}
          elseif(!$row.quiet){"$Root/$Study-overlap.csv"}
          elseif($busy){"$Root/$Study-busy.csv"}
          else{$log}
    [pscustomobject]$row | Export-Csv -LiteralPath $dest -NoTypeInformation -Append
    return $proc
}

for($r=1;$r -le $Rounds;$r++){
    for($j=0;$j -lt $cases.Count;$j++){
        $offset=if($r%2){$j}else{$cases.Count-1-$j}
        $case=$cases[($offset+[int][math]::Floor(($r-1)/2))%$cases.Count]
        if(($Only.Count -and $case.id -notin $Only) -or $done["$($case.sha)/$r"]){continue}
        $proc=Measure-CalculationCase $case $r
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        if(!$proc.WaitForExit(60000)){throw "Excel instance $($proc.Id) did not exit"}
        $proc.Dispose()
    }
}
