# Run from the repository root with local trusted samples. Open private, read-only
# instances and compare effective formats, including after Excel SaveCopyAs.
param([Parameter(Mandatory)][string]$Root, [string]$Optimized='repaired', [string]$Previous,
      [int[]]$Samples=@(15,8,14), [switch]$Roundtrip)
$ErrorActionPreference='Stop'
$dir=(New-Item -ItemType Directory -Path $Root).FullName
$business=@{
    5='A1 A2 H2 A3 C4 H858 D858 E867 F867 G867'
    12='A1 G1 H1 G2 H2 G1586 H1586 AD1586 AD1590 M1592 V1593'
    8='A1 K1 A2 J2 K2 K1484 K1527 K1689'
    13='A1 N1 A2 H2 N2 H185 N501 N875 N1243 N1254'
}
$reserved=@{
    5='A23 G23 H23 J23 M2 A400 J400 H856 H857 A868 B868 G868 H868 I868 J868 B32768 H32768 IS1 IS64690'
    12='H1587 G1587 G1590 H1593 G1046116 H1046116'
    8='L1 XER2 XER1689'
    13='O1 XER2 XER1254'
}
$removed=@{
    5='N2 IS2 N868 IS868 N32768 IS64689 M23 M400 M856 M867 K868 M868 M64689'
    12='G1594 H1594 H32768 H500000 H1046115'
    8='L2 IV2 IW2 XEQ2 L1484 IW1484 L1527 IW1527 XEQ1688 L1689'
    13='O2 IV2 IW2 XEQ2 O185 O501 O795 O875 O1243 IW1244 XEQ1253 O1254'
}
$outside=@{5='A64691 B64691 H64691 N64691 IS64691 IT868 N100000';12='G1046117 H1046117 H1048576 AH1594';8='XES2 XFD1484 XET2 XFD2';13='XES2 XFD1243 XET2 XFD2'}
function Read-Formats($book,$sample,$variant,$phase){
    $sheets=if($sample -eq 15){5,12}else{8,13}
    foreach($j in $sheets){
        $sheet=$book.Worksheets.Item($j)
        if($phase -eq 'open'){
            $used=$sheet.UsedRange
            [pscustomobject]@{
                sample=$sample;variant=$variant;phase=$phase;sheet=$j
                used=$used.Address();last=$sheet.Cells.SpecialCells(11).Address()
                filter=$sheet.AutoFilter.Range.Address();comments=$sheet.Comments.Count
                nonempty=$book.Application.WorksheetFunction.CountA($used)
                width=$used.Width;height=$used.Height;excel="$($book.Application.Version).$($book.Application.Build)"
            } | Export-Csv "$dir/sheets.csv" -Append -NoTypeInformation
        }
        $points=[ordered]@{business=$business[$j];reserved=$reserved[$j];removed=$removed[$j];outside=$outside[$j]}
        foreach($zone in $points.Keys){
            if(!$points[$zone]){continue}
            foreach($address in $points[$zone].Split(' ')){
                $r=$sheet.Range($address)
                $probe=$zone -eq 'outside'
                $states=if($phase -eq 'open' -and $probe){'before','entered'}else{$phase}
                foreach($state in $states){
                    if($probe){
                        if($state -eq 'before' -and $null -ne $r.Value2){throw "Unexpected existing value $address"}
                        if($state -eq 'entered'){$r.Value2=12345.0}
                        if($state -ne 'before' -and $r.Value2 -ne 12345.0){throw "Value mismatch $address"}
                    }
                    $f=$r.Font
                    [pscustomobject]@{
                        sample=$sample;variant=$variant;phase=$state;sheet=$j;cell=$address
                        zone=$zone
                        size=$f.Size;face=$f.Name;bold=$f.Bold;italic=$f.Italic;underline=$f.Underline
                        strike=$f.Strikethrough;color=$f.Color;theme=$f.ThemeFont;style=$r.Style.Name
                        num=$r.NumberFormat;horizontal=$r.HorizontalAlignment;vertical=$r.VerticalAlignment
                        wrap=$r.WrapText;orientation=$r.Orientation;shrink=$r.ShrinkToFit;indent=$r.IndentLevel
                        fill=$r.Interior.Pattern;bg=$r.Interior.Color;lines=$r.Borders.LineStyle
                        locked=$r.Locked;protectedFormula=$r.FormulaHidden;rowHeight=$r.RowHeight
                        hidden=$r.EntireRow.Hidden;colWidth=$r.ColumnWidth
                    } | Export-Csv "$dir/formats.csv" -Append -NoTypeInformation
                }
            }
        }
    }
}
foreach($i in $Samples){
    $variants=@('optimized','source')
    if($Previous){$variants+='old'}
    foreach($variant in $variants){
        $path=if($variant -eq 'source'){"sample/workbook$i.xlsx"}elseif($variant -eq "old"){"$Previous/workbook$i.xlsx"}else{"$Optimized/workbook$i.xlsx"}
        $x=New-Object -ComObject Excel.Application
        if($x.Workbooks.Count){throw 'Expected private instance'}
        try{
            $x.AutomationSecurity=3
            $x.EnableEvents=$false
            $x.DisplayAlerts=$false
            $copy="$dir/$i-$variant.xlsx"
            foreach($phase in 'open','reopen'){
                if($phase -eq 'reopen'){
                    if(!$Roundtrip -or $variant -eq 'old'){break}
                    $path=$copy
                }
                $book=$x.Workbooks.Open((Resolve-Path -LiteralPath $path).Path,0,$true)
                try{
                    if($book.RepairMode -or !$book.ReadOnly){throw "Unexpected open $path"}
                    Read-Formats $book $i $variant $phase
                    Write-Output "$i $variant $phase"
                    if($Roundtrip -and $phase -eq 'open' -and $variant -ne 'old'){$book.SaveCopyAs($copy)}
                }finally{$book.Close($false)}
            }
        }finally{
            $x.Quit()
            $x=$null
            $book=$null
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
        }
    }
}
foreach($name in 'sheets','formats'){
    $records=Import-Csv "$dir/$name.csv"
    if($name -eq "formats"){$records=$records | Where-Object zone -NE removed}
    $fields=$records[0].PSObject.Properties.Name | Where-Object {$_ -ne 'variant'}
    $diff=Compare-Object -ReferenceObject @($records | Where-Object variant -EQ source) -DifferenceObject @($records | Where-Object variant -EQ optimized) -Property $fields
    if($diff){
        $diff | Export-Csv "$dir/$name-diff.csv" -NoTypeInformation
        throw "Mismatch in $name"
    }
}
