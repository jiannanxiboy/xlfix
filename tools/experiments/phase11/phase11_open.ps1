# Isolated, ordinary read-only opens. No link updates, forced calculation or saves.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase11'), [int]$Rounds=3, [string]$Log="open",
      [string[]]$Groups=@('PACK','NAMES','CHAIN','CACHE','PLAIN','REST','EMPTY'))
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$logfile="$root/$Log.csv"
if(Test-Path -LiteralPath $logfile){throw 'New log required'}
$t=[Diagnostics.Stopwatch]::new()
for($r=1;$r -le $Rounds;$r++){
    for($i=0;$i -lt $Groups.Count;$i++){
        $g=$Groups[(($r-1)*2+$i)%$Groups.Count]
        $path="$root/probes/$g.xlsx"
        if(!(Test-Path -LiteralPath $path)){throw "Missing $g"}
        $x=New-Object -ComObject Excel.Application
        try{
            if($x.Workbooks.Count){throw 'Expected a private instance'}
            $x.AutomationSecurity=3
            $x.EnableEvents=$false
            $x.DisplayAlerts=$false
            $t.Restart()
            $b=$x.Workbooks.Open($path,0,$true)
            $ms=$t.ElapsedMilliseconds
            try{
                if($b.Worksheets.Count -ne 16 -or $b.RepairMode -or !$b.ReadOnly){throw "Unexpected open $g"}
                $result=[ordered]@{round=$r;group=$g;open_ms=$ms;mode=$x.Calculation;
                    state=$x.CalculationState;active=$b.ActiveSheet.Index;styles=$b.Styles.Count;
                    saved=$b.Saved;excel=$x.Version+'.'+$x.Build}
                if($result.mode -ne -4135){throw 'Expected manual calculation'}
                if($r -eq 1){
                    $n=0
                    foreach($sh in $b.Worksheets){$n += $x.WorksheetFunction.CountA($sh.UsedRange)}
                    $result['nonempty']=$n
                    if($n -ne $(switch($g){'REST'{2336562} 'EMPTY'{0} default{9025091}})){
                        Write-Warning "Check stored values $g $n"
                    }
                }else{$result['nonempty']=$null}
                [pscustomobject]$result | Export-Csv $logfile -NoTypeInformation -Append
                Write-Output "$r $g $ms"
            }finally{$b.Close($false)}
        }finally{
            $x.Quit()
            $x=$null
            $sh=$null
            $b=$null
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
        }
    }
}
