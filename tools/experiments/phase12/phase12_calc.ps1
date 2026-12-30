# Keep all edits and recalculations in disposable workbooks. No Save or SaveAs.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase12'))
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/summary.csv"
if(Test-Path -LiteralPath $log){throw 'Fresh log required'}
Add-Type -TypeDefinition @'
using System;
public static class CompareResults {
    public static int Diff(object[,] a,object[,] b) {
        int n=0;
        for(int i=1;i<=a.GetLength(0);i++) for(int j=1;j<=a.GetLength(1);j++)
            if(!object.Equals(a[i,j],b[i,j]))n++;
        return n;
    }
}
'@
$t=[Diagnostics.Stopwatch]::new()
foreach($g in 'PACK','SWAP','BOUND'){
    $path=if($g -eq 'PACK'){(Resolve-Path -LiteralPath "$root/../phase11/probes/PACK.xlsx").Path}else{"$root/probes/$g.xlsx"}
    $x=New-Object -ComObject Excel.Application
    try{
        if($x.Workbooks.Count){throw "Expected private instance"}
        $x.AutomationSecurity=3
        $x.EnableEvents=$false
        $x.DisplayAlerts=$false
        $t.Restart()
        $b=$x.Workbooks.Open($path,0,$true)
        $open=$t.ElapsedMilliseconds
        try{
            if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Workbooks.Count -ne 1 -or $x.Calculation -ne -4135){throw 'Unexpected open'}
            $sh=$b.Worksheets.Item(1)
            $area=$sh.Range("A1:CS354")
            $before=$area.Value2
            if($g -eq 'PACK'){$baseline=$before}
            $initial=[CompareResults]::Diff($baseline,$before)
            Write-Output "$g open $open differences $initial"
            for($i=1;$i -le 3;$i++){
                $t.Restart()
                $x.CalculateFull()
                $ms=$t.ElapsedMilliseconds
                $current=$area.Value2
                if($g -eq 'PACK' -and $i -eq 1){$ref=$current}
                $diff=[CompareResults]::Diff($ref,$current)
                $change=[CompareResults]::Diff($before,$current)
                [pscustomobject]@{group=$g;round=$i;open_ms=$open;full_ms=$ms;initial_diff=$initial;
                    diff_vs_pack=$diff;diff_vs_cache=$change;state=$x.CalculationState;mode=$x.Calculation} |
                    Export-Csv $log -NoTypeInformation -Append
                Write-Output "$g $i $ms $diff"
            }
            $source=$b.Worksheets.Item(14)
            $f=$sh.Range("F6")
            $old=[double]$f.Value2
            $key1=$sh.Range("E2").Value2
            $key2=$sh.Range("C6").Value2
            if($null -eq $key1 -or $null -eq $key2){throw 'Missing input'}
            foreach($addr in 'A1562','K1562','Q1562'){
                if($null -ne $source.Range($addr).Value2 -or $source.Range($addr).HasFormula){throw "Not empty $addr"}
            }
            $source.Range("A1562").Value2=$key1
            $source.Range("Q1562").Value2=$key2
            $source.Range("K1562").Value2=[double]1000
            foreach($kind in 'append','filter','unfilter'){
                if($kind -eq 'filter'){$source.Range("A1:Q1562").AutoFilter(1,"<>"+$key1) | Out-Null}
                if($kind -eq 'unfilter' -and $source.FilterMode){$source.ShowAllData()}
                $f.Calculate()
                $delta=[math]::Round(([double]$f.Value2-$old),6)
                [pscustomobject]@{group=$g;test=$kind;hidden=$source.Range("A1562").EntireRow.Hidden;
                    delta=$delta} | Export-Csv "$root/append.csv" -NoTypeInformation -Append
                Write-Output "$g $kind $delta"
            }
        }finally{$b.Close($false)}
    }finally{
        $x.Quit()
        $area=$null
        $sh=$null
        $source=$null
        $f=$null
        $x=$null
        $b=$null
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
    }
}
