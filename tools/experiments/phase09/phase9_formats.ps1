# Use only locally generated, disposable test files. No writes to source workbooks.
param([string]$Root=(Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase9'),
      [string[]]$Groups=@('BASE','ROW','FULL','COL','KEEP','DROP'))
$ErrorActionPreference="Stop"
$root=(Resolve-Path -LiteralPath $Root).Path
$dir="$root/roundtrip"
New-Item -ItemType Directory -Path $dir -ErrorAction Stop | Out-Null
$points='A2','G867','N3','N867','A868','G868','H868','J868','K868','L868','M868',
    'N868','IS868','H32768','O32768','I64689','IS64689','IS64690','N64690',
    'IT868','IV32768','IW64689','XFD64689','A64691','H64691','M64691','N64691',
    'IS64691','N1048576','IT64691'
$write='A868','H868','K868','N868','IS64689','I64689','IT868','A64691','H64691','N64691'
$checks='A868:G64689','H868:J64689','K868:M64689','N868:IS64689'
function Measure-Formats($sheet,$group,$phase,$addresses){
    foreach($addr in $addresses){
        $cell=$sheet.Range($addr)
        $font=$cell.Font
        $obj=[ordered]@{group=$group;phase=$phase;address=$addr;
            size=$font.Size;face=$font.Name;bold=$font.Bold;italic=$font.Italic;
            underline=$font.Underline;strike=$font.Strikethrough;color=$font.Color;
            theme=$font.ThemeFont;style=$cell.Style.Name;num=$cell.NumberFormat;
            horizontal=$cell.HorizontalAlignment;vertical=$cell.VerticalAlignment;
            wrap=$cell.WrapText;orientation=$cell.Orientation;shrink=$cell.ShrinkToFit;
            indent=$cell.IndentLevel;fill=$cell.Interior.Pattern;lines=$cell.Borders.LineStyle;
            locked=$cell.Locked;hidden=$cell.FormulaHidden}
        [pscustomobject]$obj | Export-Csv "$dir/format.csv" -NoTypeInformation -Append
    }
}
$t=[Diagnostics.Stopwatch]::new()
foreach($g in $Groups){
    $x=New-Object -ComObject Excel.Application
    try{
        if($x.Workbooks.Count){throw 'Expected a private instance'}
        $x.AutomationSecurity=3
        $x.DisplayAlerts=$false
        $x.EnableEvents=$false
        $output="$dir/$g.xlsx"
        $b=$x.Workbooks.Open("$root/probes/$g.xlsx",0,$true)
        try{
            if($b.Worksheets.Count -ne 12 -or $b.RepairMode){throw "Unexpected open $g"}
            $sh=$b.Worksheets.Item(5)
            $out=[ordered]@{group=$g;used=$sh.UsedRange.Address();
                last=$sh.Cells.SpecialCells(11).Address();print_area=[bool]$sh.PageSetup.PrintArea;
                filter=$sh.AutoFilter.Range.Address();comments=$sh.Comments.Count}
            $t.Restart()
            $b.SaveCopyAs("$dir/clean-$g.xlsx")
            $out.clean_save_ms=$t.ElapsedMilliseconds
            $out.clean_bytes=(Get-Item "$dir/clean-$g.xlsx").Length
            Measure-Formats $sh $g 'before' $points
            Measure-Formats $sh $g 'range' $checks
            foreach($addr in $write){
                $cell=$sh.Range($addr)
                if($null -ne $cell.Value2 -or $cell.HasFormula){throw "Cell not blank $addr"}
                $cell.Value2=[double]123.25
            }
            Measure-Formats $sh $g 'input' $write
            $t.Restart()
            $b.SaveCopyAs($output)
            $out.save_ms=$t.ElapsedMilliseconds
        }finally{$b.Close($false)}
        $out.saved_bytes=(Get-Item $output).Length
        $t.Restart()
        $b=$x.Workbooks.Open($output,0,$true)
        $out.reopen_ms=$t.ElapsedMilliseconds
        try{
            $sh=$b.Worksheets.Item(5)
            if($b.RepairMode){throw "Repair $g"}
            foreach($addr in $write){
                if($sh.Range($addr).Value2 -ne 123.25){throw "Lost input $addr"}
            }
            $out.used_after=$sh.UsedRange.Address()
            $out.formulas=$sh.Cells.SpecialCells(-4123).Count
            Measure-Formats $sh $g 'reopen' $points
            [pscustomobject]$out | Export-Csv "$dir/summary.csv" -NoTypeInformation -Append
            Write-Output "$g $($out.save_ms) $($out.reopen_ms)"
        }finally{$b.Close($false)}
    }finally{
        $x.Quit()
        $x=$null
        $sh=$null
        $cell=$null
        $b=$null
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
    }
}
