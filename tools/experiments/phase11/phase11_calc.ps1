# Use only a trusted local disposable copy. Never persist recalculated results.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase11'),[int]$Rounds=3,[string]$Group="BASE")
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$file="$root/probes/$Group.xlsx"
$log="$root/calc-$Group.csv"
if(Test-Path -LiteralPath $log){throw "Use a fresh directory"}
$t=[Diagnostics.Stopwatch]::new()
function Measure-FormulaErrors($book){
    $count=0
    foreach($ws in $book.Worksheets){
        # xlCellTypeFormulas, xlErrors. SpecialCells raises 1004 on empty results.
        try{$count += $ws.UsedRange.SpecialCells(-4123,16).CountLarge}
        catch [System.Runtime.InteropServices.COMException]{
            if($_.Exception.HResult -ne -2146827284){throw}
        }
    }
    return $count
}
for($r=1;$r -le $Rounds;$r++){
    $x=New-Object -ComObject Excel.Application
    try{
        if($x.Workbooks.Count){throw "Expected a private Excel instance"}
        $x.AutomationSecurity=3
        $x.EnableEvents=$false
        $x.DisplayAlerts=$false
        $t.Restart()
        $b=$x.Workbooks.Open($file,0,$true)
        $ms=$t.ElapsedMilliseconds
        try{
            if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Workbooks.Count -ne 1){throw "Unexpected workbook"}
            foreach($phase in 'open','dirty','full'){
                if($phase -eq 'dirty'){
                    $t.Restart()
                    $x.Calculate()
                    $ms=$t.ElapsedMilliseconds
                }
                if($phase -eq 'full'){
                    $t.Restart()
                    $x.CalculateFull()
                    $ms=$t.ElapsedMilliseconds
                }
                $result=[ordered]@{round=$r;group=$Group;phase=$phase;ms=$ms;mode=$x.Calculation;
                    state=$x.CalculationState;excel=$x.Version+'.'+$x.Build;excel_calc=$x.CalculationVersion;
                    book_calc=$b.CalculationVersion;errors=(Measure-FormulaErrors $b)}
                [pscustomobject]$result | Export-Csv $log -NoTypeInformation -Append
                Write-Output "$Group $r $phase $ms"
            }
        }finally{$b.Close($false)}
    }finally{
        $x.Quit()
        $b=$null
        $x=$null
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
    }
}
