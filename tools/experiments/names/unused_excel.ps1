# Trusted sample copies only. Keep the three groups in the same private Excel instance.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'unused-lab'),
      [int[]]$Samples=@(1,2,3,4,9,7,10,11,15,8,14),
      [string]$Log="excel.csv",[switch]$Split)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$logPath=Join-Path $root $Log
if(Test-Path -LiteralPath $logPath){throw "Use a fresh log"}
$ranges=Import-Csv "$root/ranges.csv"
$counts=Import-Csv "$root/counts.csv"
if($Split){
    $Samples=@(7,10)
    $groups=@("control","codes","rest")
    if(@($counts).Count -ne 6){throw "Missing split runs"}
}else{
    $groups=@("control","hidden","all")
    if(@($counts).Count -ne 13){throw "Missing sample runs"}
}
# Reuse the same value comparer as the dead-names experiment.
Add-Type -LiteralPath "$PSScriptRoot/NameCheck.cs"
$x=New-Object -ComObject Excel.Application
if($x.Workbooks.Count){throw "Expected a private Excel instance"}
try{
    $x.AutomationSecurity=3
    $x.EnableEvents=$false
    $x.DisplayAlerts=$false
    $warm=$x.Workbooks.Open((Resolve-Path "repaired/workbook4.xlsx").Path,0,$true)
    $warm.Close($false)
    $timer=[Diagnostics.Stopwatch]::new()
    for($round=1;$round -le 3;$round++){
        foreach($id in $Samples){
            [NameCheck]::Reset()
            $blocks=@($ranges | Where-Object {[int]$_.sample -eq $id})
            if(!$blocks.Count){throw "Missing blocks for $id"}
            for($j=0;$j -lt 3;$j++){
                $group=$groups[($round-1+$j)%3]
                $path="$root/$group/workbook$id.xlsx"
                $timer.Restart()
                $b=$x.Workbooks.Open($path,0,$true)
                $timer.Stop()
                try{
                    if($b.RepairMode -or !$b.ReadOnly -or $x.Workbooks.Count -ne 1){throw "Unexpected open state $id $group"}
                    $record=[ordered]@{sample=$id;round=$round;position=($j+1);group=$group;
                      excel="$($x.Version).$($x.Build)";mode=$x.Calculation;state=$x.CalculationState;
                      names=$b.Names.Count;open_ms=$timer.ElapsedMilliseconds;calc_ms=0;
                      checked=$null;different=$null;errors=$null}
                    $timer.Restart()
                    $x.CalculateFull()
                    $timer.Stop()
                    $record.calc_ms=$timer.ElapsedMilliseconds
                    if($x.CalculationState -ne 0){throw "Recalculation incomplete"}
                    if($round -eq 1){
                        $record.checked=0
                        $record.different=0
                        $record.errors=0
                        foreach($item in $blocks){
                            $range=$b.Worksheets.Item([int]$item.sheet).Range($item.address)
                            $key="$($item.sheet)-$($item.address)"
                            $diff=[NameCheck]::Count($key,$range.Value2,($group -eq "control"))
                            if($diff){Write-Warning "Sample $id $group block $key differs by $diff"}
                            $record.different += $diff
                            $record.checked += $range.CountLarge
                        }
                        foreach($sheet in $b.Worksheets){
                            try{$record.errors += $sheet.UsedRange.SpecialCells(-4123,16).CountLarge}
                            catch [System.Runtime.InteropServices.COMException]{
                                if($_.Exception.HResult -ne -2146827284){throw}
                            }
                        }
                    }
                    [pscustomobject]$record | Export-Csv $logPath -NoTypeInformation -Append
                    Write-Output "$id $group round $round open $($record.open_ms) calc $($record.calc_ms) differences $($record.different)"
                }finally{$b.Close($false)}
            }
        }
    }
}finally{$x.Quit()}