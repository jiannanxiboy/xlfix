# Measure first open in private instances. No full calculation or saves.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase9'), [int]$Rounds=3)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/open.csv"
if(Test-Path -LiteralPath $log){throw "Use a fresh directory"}
$groups='BASE','DROP','COL','ROW','KEEP','FULL','PACK'
$t=[Diagnostics.Stopwatch]::new()
for($r=1;$r -le $Rounds;$r++){
    for($i=0;$i -lt $groups.Count;$i++){
        $g=$groups[(($r-1)*2+$i)%$groups.Count]
        $path="$root/probes/$g.xlsx"
        $x=New-Object -ComObject Excel.Application
        try{
            if($x.Workbooks.Count){throw 'Expected a private instance'}
            $x.AutomationSecurity=3
            $x.DisplayAlerts=$false
            $x.EnableEvents=$false
            $t.Restart()
            $b=$x.Workbooks.Open($path,0,$true)
            $ms=$t.ElapsedMilliseconds
            try{
                if($b.Worksheets.Count -ne 12 -or $b.RepairMode){throw "Unexpected open $g"}
                $sh=$b.Worksheets.Item(5)
                $used=$sh.UsedRange.Address()
                $out=[ordered]@{round=$r;group=$g;open_ms=$ms;mode=$x.Calculation;
                    state=$x.CalculationState;active=$b.ActiveSheet.Index;used=$used;
                    filter=$sh.AutoFilter.Range.Address();comments=$sh.Comments.Count;
                    formulas=$sh.Cells.SpecialCells(-4123).Count; saved=$b.Saved}
                [pscustomobject]$out | Export-Csv $log -NoTypeInformation -Append
                Write-Output "$r $g $ms $used"
            }finally{$b.Close($false)}
        }finally{$x.Quit()}
    }
}
