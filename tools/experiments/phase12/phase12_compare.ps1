# Full-package controls, measuring only private, unsaved Excel instances.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase12'),[int]$Rounds=3)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/name-open.csv"
if(Test-Path -LiteralPath $log){throw 'Fresh log required'}
$valueLog="$root/name-values.csv"
. "$PSScriptRoot/phase12_values.ps1"
$groups=@('PACK','NAMED_SHARED','NAMED')
$bad=@()
$t=[Diagnostics.Stopwatch]::new()
for($r=1;$r -le $Rounds;$r++){
    for($i=0;$i -lt $groups.Count;$i++){
        $g=$groups[($i+$r-1)%$groups.Count]
        if($bad -contains $g){continue}
        $path=if($g -eq 'PACK'){(Resolve-Path -LiteralPath "$root/../phase11/probes/PACK.xlsx").Path}else{"$root/probes/$g.xlsx"}
        $x=New-Object -ComObject Excel.Application
        try{
            if($x.Workbooks.Count){throw "Expected private instance"}
            $x.AutomationSecurity=3
            $x.EnableEvents=$false
            $x.DisplayAlerts=$false
            $t.Restart()
            try{$b=$x.Workbooks.Open($path,0,$true)}
            catch{
                if($g -eq 'PACK'){throw}
                $bad+=$g
                Write-Output "$g failed $($_.Exception.HResult)"
                continue
            }
            $ms=$t.ElapsedMilliseconds
            try{
                if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Workbooks.Count -ne 1 -or $x.Calculation -ne -4135){throw 'Unexpected open'}
                $result=[ordered]@{group=$g;round=$r;open_ms=$ms;mode=$x.Calculation;state=$x.CalculationState;names=$b.Names.Count;saved=$b.Saved;full_ms=$null}
                Write-Output "$g open $r $ms"
                if($r -eq 1){
                    Compare-Sample $b $g 'open'
                    $t.Restart()
                    $x.CalculateFull()
                    $result.full_ms=$t.ElapsedMilliseconds
                    Compare-Sample $b $g 'full'
                }
                [pscustomobject]$result|Export-Csv $log -NoTypeInformation -Append
            }finally{$b.Close($false)}
        }finally{
            $x.Quit()
            $x=$null
            $b=$null
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
        }
    }
}
