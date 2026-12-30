# Verify failure cases under the same normal-open conditions as the control.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase11'),[string[]]$Groups=@('ONE','SHARED','ORDERED','PACK'),
      [string]$Log='shared-open-check')
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$log="$root/$Log.csv"
if(Test-Path $log){throw 'New log required'}
foreach($g in $Groups){
    $x=New-Object -ComObject Excel.Application
    try{
        if($x.Workbooks.Count){throw 'Expected private instance'}
        $x.AutomationSecurity=3
        $x.EnableEvents=$false
        $x.DisplayAlerts=$false
        $p=(Resolve-Path -LiteralPath "$root/probes/$g.xlsx").Path
        $t=[Diagnostics.Stopwatch]::StartNew()
        $book=$null
        try{
            $book=$x.Workbooks.Open($p,0,$true)
            $ms=$t.ElapsedMilliseconds
            $status=if($book.Worksheets.Count -eq 16 -and !$book.RepairMode){'opened'}else{'unexpected'}
        }catch{
            $ms=$t.ElapsedMilliseconds
            $status='0x'+$_.Exception.HResult.ToString("X8")
        }finally{
            if($book){$book.Close($false)}
        }
        [pscustomobject]@{group=$g;status=$status;ms=$ms} | Export-Csv $log -Append -NoTypeInformation
        Write-Output "$g $status $ms"
    }finally{$x.Quit()}
}
