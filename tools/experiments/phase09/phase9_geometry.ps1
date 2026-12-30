# Check geometry, including height adaptation to future multiline input.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase9'))
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/geometry.csv"
if(Test-Path -LiteralPath $log){throw 'Fresh run required'}
$x=New-Object -ComObject Excel.Application
try{
    if($x.Workbooks.Count){throw 'Expected a private instance'}
    $x.AutomationSecurity=3
    $x.DisplayAlerts=$false
    $x.EnableEvents=$false
    foreach($g in 'ROW','AUTO','FIXED','COL','FULL','BASE'){
        $copy="$root/roundtrip/clean-$g.xlsx"
        foreach($phase in 'original','saved'){
            $path=if($phase -eq 'original'){"$root/probes/$g.xlsx"}else{$copy}
            $b=$x.Workbooks.Open($path,0,$true)
            try{
                if($b.RepairMode -or $b.Worksheets.Count -ne 12){throw "Check $g"}
                $sh=$b.Worksheets.Item(5)
                $out=[ordered]@{group=$g;phase=$phase;used=$sh.UsedRange.Address()
                    standard=$sh.StandardHeight;previous=$sh.Range("A867").RowHeight
                    first=$sh.Range("A868").RowHeight;middle=$sh.Range("A32768").RowHeight
                    end=$sh.Range("A64689").RowHeight;anchor=$sh.Range("A64690").RowHeight
                    below=$sh.Range("A64691").RowHeight;bottom=$sh.Range("A64690").Top
                    width=$sh.Range("A1:IS1").Width;size=$sh.Range("N868").Font.Size
                    right=$sh.Range("IT868").Font.Size;next=$sh.Range("N64691").Font.Size}
                if($phase -eq 'original' -and $g -in 'FIXED','AUTO'){
                    if(Test-Path $copy){throw "Existing copy"}
                    $b.SaveCopyAs($copy)
                }
                $cell=$sh.Range("A868")
                if($null -ne $cell.Value2 -or $cell.HasFormula){throw 'Not empty'}
                $cell.WrapText=$true
                $cell.Value2="one`ntwo`nthree"
                $out.wrap_height=$cell.RowHeight
                [pscustomobject]$out | Export-Csv $log -NoTypeInformation -Append
                Write-Output "$g $phase $($out.first) $($out.wrap_height)"
            }finally{$b.Close($false)}
        }
    }
}finally{$x.Quit()}
