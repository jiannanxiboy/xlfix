# Trusted local fixtures only. Use a private Excel instance, no link update or save.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'dead-v2'),[string]$New="repaired",[int]$Rounds=4,
      [switch]$Original,[switch]$Compare,[int[]]$Samples=@(7,10,11,8,14),
      [switch]$ProbeSingles,[switch]$ProbeShadows,[switch]$ProbeCompounds)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$paths=@{before="$root/before";after=(Resolve-Path -LiteralPath $New).Path;original=(Resolve-Path sample).Path}
$log=if($Compare){"$root/values.csv"}elseif($Original){"$root/original.csv"}else{"$root/open.csv"}
if(Test-Path -LiteralPath $log){throw "Use a fresh log path: $log"}
if($Original -or $Compare){$Rounds=1}
if($ProbeShadows -and (!$Compare -or $ProbeSingles -or (Test-Path "$root/shadow-values.csv"))){
    throw "Use -ProbeShadows with -Compare in a fresh experiment directory"
}
if($ProbeSingles -and !$Compare){throw "Use -ProbeSingles with -Compare"}
if($ProbeCompounds){
    if(!$Compare){throw "Use -ProbeCompounds with -Compare"}
    $compounds=Import-Csv "$root/compounds.csv"
}
if($Compare){
    if($ProbeSingles){$probes=Import-Csv "$root/probes.csv"}
    $ranges=Import-Csv "$root/ranges.csv"
    Add-Type -LiteralPath "$PSScriptRoot/NameCheck.cs"
}
$x=New-Object -ComObject Excel.Application
if($x.Workbooks.Count){throw "Expected a private Excel instance"}
try {
    $x.AutomationSecurity=3
    $x.EnableEvents=$false
    $x.DisplayAlerts=$false
    $warm=$x.Workbooks.Open((Resolve-Path "repaired/workbook4.xlsx").Path,0,$true)
    $warm.Close($false)
    $timer=[Diagnostics.Stopwatch]::new()
    for($r=1;$r -le $Rounds;$r++){
        foreach($id in $Samples){
            if($Compare){[NameCheck]::Reset()}
            $order=if($Original){'original'}elseif(!$Compare -and (($r+$id)%2 -eq 0)){'after','before'}else{'before','after'}
            foreach($group in $order){
                $file=Join-Path $paths[$group] "workbook$id.xlsx"
                $timer.Restart()
                $b=$x.Workbooks.Open($file,0,$true)
                $timer.Stop()
                try{
                    if($b.RepairMode -or !$b.ReadOnly -or $x.Workbooks.Count -ne 1){throw "Unexpected open state"}
                    $record=[ordered]@{sample=$id;round=$r;group=$group;open_ms=$timer.ElapsedMilliseconds;
                        excel="$($x.Version).$($x.Build)";names=$b.Names.Count;mode=$x.Calculation;state=$x.CalculationState}
                    if($Compare){
                        $x.CalculateFull()
                        if($x.CalculationState -ne 0){throw "Recalculation incomplete"}
                        $record.checked=0
                        $record.different=0
                        $record.errors=0
                        foreach($item in $ranges){
                            if([int]$item.sample -ne $id){continue}
                            $range=$b.Worksheets.Item([int]$item.sheet).Range($item.address)
                            $key="$($item.sheet)-$($item.address)"
                            $diff=[NameCheck]::Count($key,$range.Value2,($group -eq "before"))
                            if($diff){Write-Warning "Sample $id block $key has $diff differences"}
                            $record.different += $diff
                            $record.checked += $range.CountLarge
                        }
                        foreach($sheet in $b.Worksheets){
                            try{$record.errors += $sheet.UsedRange.SpecialCells(-4123,16).CountLarge}
                            catch [System.Runtime.InteropServices.COMException]{
                                if($_.Exception.HResult -ne -2146827284){throw}
                            }
                        }
                        if($ProbeCompounds){
                            $record.compounds=0
                            $record.ref_errors=0
                            $record.value_errors=0
                            $record.name_errors=0
                            if($group -eq "before"){
                                foreach($p in $compounds){
                                    if([int]$p.sample -ne $id){continue}
                                    if($p.token -cnotmatch '^[\p{L}_\\][\p{L}_0-9.\\]*$'){throw "Unexpected identifier"}
                                    $code=$b.Worksheets.Item([int]$p.sheet).Evaluate("IFERROR(ERROR.TYPE($($p.token)),0)")
                                    switch($code){
                                        3 {$record.value_errors++}
                                        4 {$record.ref_errors++}
                                        5 {$record.name_errors++}
                                        default {throw "Unexpected result in sample $id at probe $($record.compounds)"}
                                    }
                                    $record.compounds++
                                }
                                if(!$record.compounds){throw "No compound probes for sample $id"}
                            }
                        }
                        if($ProbeSingles){
                            # Read-only, in-memory evaluation of individual identifiers only.
                            $record.removed_ref=0
                            $record.removed_name=0
                            $record.removed_other=0
                            $record.kept_ref=0
                            $record.kept_other=0
                            foreach($p in $probes){
                                if([int]$p.sample -ne $id){ continue }
                                if($p.token -cnotmatch '^[\p{L}_\\]$'){throw "Unexpected identifier"}
                                $v=$b.Worksheets.Item([int]$p.sheet).Evaluate("ERROR.TYPE($($p.token))")
                                if($p.action -eq "removed"){
                                    if($v -eq 4){$record.removed_ref++}
                                    elseif($v -eq 5){$record.removed_name++}
                                    else{$record.removed_other++}
                                }elseif($v -eq 4){$record.kept_ref++}
                                else{$record.kept_other++}
                            }
                            if(!$record.removed_ref -and !$record.removed_name -and !$record.removed_other){
                                throw "No single-character deletion probes for sample $id"
                            }
                        }
                        if($ProbeShadows){
                            # After the full comparison only. All edits live in this private
                            # read-only session and are discarded by Close(false).
                            $probes=@(Import-Csv "$root/probes.csv" | Where-Object {
                                [int]$_.sample -eq $id -and $_.representative -eq '1'
                            })
                            if($probes.Count -ne 24){throw 'Unexpected shadow groups'}
                            $mode=$x.Calculation
                            try{
                                $x.Calculation=-4135
                                $j=0
                                foreach($p in $probes){
                                    $j++
                                    $key=$p.token
                                    if($key -cnotmatch '^[\p{L}_][\p{L}_0-9.]*$'){throw 'Unexpected identifier'}
                                    $sheet=$b.Worksheets.Item([int]$p.sheet)
                                    $global=$b.Names.Item($key)
                                    if($global.Name -ne $key){throw 'Ambiguous global'}
                                    $code=$sheet.Evaluate("IFERROR(ERROR.TYPE(INDEX($key,1,1)),0)")
                                    $ref=$sheet.Evaluate("ISREF($key)")
                                    $global.RefersTo='=42'
                                    $control=$b.Worksheets.Item(1).Evaluate("IFERROR($key,-1)")
                                    $observed=$sheet.Evaluate("IFERROR($key,-1)")
                                    if($control -ne 42){throw "Control did not resolve the global on sample $id"}
                                    [pscustomobject][ordered]@{sample=$id;group=$group;idx=$j;kind=$p.kind;
                                        weight=$p.weight;code=$code;isref=$ref;control=$control;observed=$observed} |
                                        Export-Csv "$root/shadow-values.csv" -NoTypeInformation -Append
                                }
                            }finally{$x.Calculation=$mode}
                        }
                        if(!$record.checked){throw "No formula ranges"}
                    }
                    [pscustomobject]$record | Export-Csv $log -NoTypeInformation -Append
                    Write-Output ($record | ConvertTo-Json -Compress)
                }finally{$b.Close($false)}
            }
        }
    }
}finally{$x.Quit()}
if($Compare){
    $results=Import-Csv $log
    foreach($pair in $results | Group-Object sample){
        $a,$b=$pair.Group
        if($a.errors -ne $b.errors -or $a.checked -ne $b.checked -or [int]$b.different){
            throw "Recalculation differs for sample $($pair.Name)"
        }
    }
}
