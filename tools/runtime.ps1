$ErrorActionPreference="Stop"
$x=New-Object -ComObject Excel.Application
if ($x.Workbooks.Count) { throw "Expected an empty Excel instance" }
try {
    $x.AutomationSecurity=3
    $x.EnableEvents=$false
    $x.DisplayAlerts=$false
    foreach($dir in "sample","repaired"){
        $b=$x.Workbooks.Open((Resolve-Path "$dir/workbook8.xlsx").Path,0,$true)
        try {
            foreach($i in 8,13){
                $r=$b.Worksheets.Item($i).UsedRange
                $t=[Diagnostics.Stopwatch]::StartNew()
                for($k=0;$k -lt 10;$k++){ $n=$x.WorksheetFunction.CountA($r) }
                $t.Stop()
                "$dir sheet=$i rows=$($r.Rows.Count) cols=$($r.Columns.Count) nonempty=$n CountA_x10_ms=$($t.ElapsedMilliseconds)"
            }
        }finally{$b.Close($false)}
    }
}finally{$x.Quit()}
