# Save a clean candidate, then compare it with the control. Never save edits or full calculations.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase12'))
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $Root).Path
$valueLog="$root/roundtrip-values.csv"
$copy="$root/resaved.xlsx"
if((Test-Path $copy) -or (Test-Path $valueLog)){throw "Fresh output required"}
. "$PSScriptRoot/phase12_values.ps1"
$t=[Diagnostics.Stopwatch]::new()
foreach($g in 'PACK','RESAVED'){
    $x=New-Object -ComObject Excel.Application
    try{
        if($x.Workbooks.Count){throw 'Expected private instance'}
        $x.AutomationSecurity=3
        $x.EnableEvents=$false
        $x.DisplayAlerts=$false
        $path=if($g -eq 'PACK'){(Resolve-Path -LiteralPath "$root/../phase11/probes/PACK.xlsx").Path}else{"$root/probes/NAMED_SHARED.xlsx"}
        $t.Restart()
        $b=$x.Workbooks.Open($path,0,$true)
        $ms=$t.ElapsedMilliseconds
        try{
            if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Calculation -ne -4135){throw "Unexpected open"}
            $result=[ordered]@{group=$g;open_ms=$ms;save_ms=$null;reopen_ms=$null;bytes=$null}
            if($g -eq 'RESAVED'){
                $t.Restart()
                $b.SaveCopyAs($copy)
                $result.save_ms=$t.ElapsedMilliseconds
                $b.Close($false)
                $b=$null
                $t.Restart()
                $b=$x.Workbooks.Open($copy,0,$true)
                $result.reopen_ms=$t.ElapsedMilliseconds
                $result.bytes=(Get-Item $copy).Length
                if($b.RepairMode -or $b.Worksheets.Count -ne 16 -or $x.Calculation -ne -4135){throw 'Unexpected reopen'}
            }
            Compare-Sample $b $g 'open'
            $x.CalculateFull()
            Compare-Sample $b $g 'full'
            if($g -eq 'PACK'){
                $ws=$b.Worksheets.Item(1)
                $cols='F','G','H','T','L','I'
                for($r=1;$r -le 3;$r++){
                    for($i=0;$i -lt $cols.Count;$i++){
                        $col=$cols[($i+($r-1)*2)%$cols.Count]
                        $range=$ws.Range($col+'6:'+$col+'342')
                        $t.Restart()
                        $range.Calculate()
                        $ms=$t.Elapsed.TotalMilliseconds
                        [pscustomobject]@{round=$r;col=$col;ms=[math]::Round($ms,3)} |
                            Export-Csv "$root/columns.csv" -Append -NoTypeInformation
                    }
                }
            }
            $lookup=$b.Worksheets.Item(6)
            $k1=$lookup.Range("D3").Value2
            $k2=$lookup.Range("D35").Value2
            if($null -eq $k1 -or $null -eq $k2 -or $k1 -eq $k2){throw 'Expected distinct lookup keys'}
            $old1=$lookup.Range("A3").Value2
            $old2=$lookup.Range("A35").Value2
            $lookup.Range("D3").Value2=$k2
            $lookup.Range("D35").Value2=$k1
            $x.CalculateFull()
            $result.master_changed=![object]::Equals($old1,$lookup.Range("A3").Value2)
            $result.member_changed=![object]::Equals($old2,$lookup.Range("A35").Value2)
            Compare-Sample $b $g 'edit'
            [pscustomobject]$result|Export-Csv "$root/roundtrip.csv" -NoTypeInformation -Append
            Write-Output "$g complete"
        }finally{if($b){$b.Close($false)}}
    }finally{
        $x.Quit()
        $b=$null
        $ws=$null
        $range=$null
        $lookup=$null
        $x=$null
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
    }
}
