Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
public static class SheetCheck {
    static Dictionary<string,object[,]> control = new Dictionary<string,object[,]>();
    public static void Reset(){control.Clear();}
    public static int Diff(string key, object[,] values, bool save) {
        if(save){control.Add(key,values);return 0;}
        var a=control[key];
        if(a.GetLength(0)!=values.GetLength(0)||a.GetLength(1)!=values.GetLength(1))
            throw new Exception("Shape mismatch");
        int n=0;
        for(int i=1;i<=a.GetLength(0);i++) for(int j=1;j<=a.GetLength(1);j++)
            if(!object.Equals(a[i,j],values[i,j]))n++;
        return n;
    }
}
'@
[SheetCheck]::Reset()
function Compare-Sample($book,$group,$stage){
    foreach($def in '1 A CS 354','6 A U 63159','8 A P 81804','9 A P 19329','10 A R 267363','15 A R 187968'){
        $id,$start,$end,$max=$def.Split(' ')
        $sheet=$book.Worksheets.Item([int]$id)
        $diff=0
        $count=0
        $cols=if($id -eq '1'){@($start)}else{@($start,$end)}
        foreach($col in $cols){
            $right=if($id -eq '1'){'CS'}else{$col}
            for($lo=1;$lo -le [int]$max;$lo+=32768){
                $hi=[math]::Min($lo+32767,[int]$max)
                $range=$sheet.Range("$col$lo`:$right$hi")
                $values=$range.Value2
                $count+=$values.Length
                $diff+=[SheetCheck]::Diff("$stage-$id-$lo-$col",$values,($group -eq 'PACK'))
            }
        }
        [pscustomobject]@{group=$group;stage=$stage;sheet=$id;checked=$count;different=$diff} |
            Export-Csv $valueLog -NoTypeInformation -Append
    }
}
