# Only for trusted, local cache fixtures made by check_name_shadows.py.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'name-shadow'),[int[]]$Samples=@(8,14),[switch]$LiveSource)
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$probes=Import-Csv "$root/probes.csv"
$log=if($LiveSource){"$root/live-values.csv"}else{"$root/cache-values.csv"}
$inputDir=if($LiveSource){$root}else{"$root/cache"}
if(Test-Path -LiteralPath $log){throw "Use a fresh cache experiment directory"}
$x=New-Object -ComObject Excel.Application
if($x.Workbooks.Count){throw "Expected a private Excel instance"}
try{
    $x.AutomationSecurity=3
    $x.EnableEvents=$false
    $x.DisplayAlerts=$false
    if($LiveSource){
        # An unsaved local workbook stands in for a working external source.
        $mock=$x.Workbooks.Add(-4167)
        $src=$mock.Worksheets.Item(1)
        $src.Name="Fixture"
        $src.Range("A1:K4747").Value2=42.0
    }
    foreach($id in $Samples){
        foreach($stage in 'before','after'){
            $b=$x.Workbooks.Open("$inputDir/$stage/workbook$id.xlsx",0,$true)
            try{
                if($b.RepairMode -or !$b.ReadOnly -or $x.Workbooks.Count -ne (1+[int]$LiveSource.IsPresent)){throw "Unexpected open state"}
                $j=0
                foreach($p in $probes){
                    if([int]$p.sample -ne $id -or $p.representative -ne '1'){continue}
                    $key=$p.token
                    if($key -cnotmatch '^[\p{L}_][\p{L}_0-9.]*$'){throw "Unexpected identifier"}
                    if($LiveSource -and $p.kind -ne "broken"){
                        if($p.address -cnotmatch '^\$[A-Z]\$\d+(:\$[A-Z]\$\d+)?$'){throw "Unexpected address"}
                        $global=$b.Names.Item($key)
                        if($global.Name -ne $key){throw "Not a global name"}
                        $global.RefersTo="='[$($mock.Name)]Fixture'!$($p.address)"
                    }
                    $expr="IFERROR(INDEX($key,1,1),-1)"
                    $j++
                    $control=$b.Worksheets.Item(1).Evaluate($expr)
                    $value=$b.Worksheets.Item([int]$p.sheet).Evaluate($expr)
                    [pscustomobject][ordered]@{sample=$id;group=$stage;idx=$j;kind=$p.kind;
                        weight=$p.weight;control=$control;observed=$value} |
                        Export-Csv $log -NoTypeInformation -Append
                }
                if($j -ne 24){throw "Missing probe"}
                Write-Output "Sample $id $stage checked $j groups"
            }finally{$b.Close($false)}
        }
    }
}finally{
    if($LiveSource -and $null -ne $mock){$mock.Close($false)}
    $x.Quit()
}
