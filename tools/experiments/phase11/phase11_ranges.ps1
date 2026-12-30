# Developer-only local calculation timings. Do not save recalculated data.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase11'),[int]$Rounds=3)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/ranges.csv"
if(Test-Path -LiteralPath $log){throw 'Fresh log required'}
$tabs=@(Import-Csv "$root/sheets.csv" | Where-Object {[int]$_.formulas -gt 0})
$t=[Diagnostics.Stopwatch]::new()
$x=New-Object -ComObject Excel.Application
try{
    if($x.Workbooks.Count){throw 'Expected a private instance'}
    $x.AutomationSecurity=3
    $x.EnableEvents=$false
    $x.DisplayAlerts=$false
    $b=$x.Workbooks.Open("$root/probes/BASE.xlsx",0,$true)
    try{
        if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Calculation -ne -4135){throw 'Unexpected workbook'}
        for($r=1;$r -le $Rounds;$r++){
            for($j=0;$j -lt $tabs.Count;$j++){
                $tab=$tabs[($j+4*($r-1))%$tabs.Count]
                $rg=$b.Worksheets.Item([int]$tab.sheet).UsedRange
                $t.Restart()
                $rg.Calculate()
                $ms=$t.Elapsed.TotalMilliseconds
                [pscustomobject]@{round=$r;sheet=$tab.sheet;formulas=$tab.formulas;
                    ms=[math]::Round($ms,2);mode=$x.Calculation;state=$x.CalculationState} |
                    Export-Csv $log -Append -NoTypeInformation
                Write-Output "$r $($tab.sheet) $ms"
            }
        }
    }finally{$b.Close($false)}
}finally{$x.Quit()}
