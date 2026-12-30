using System;
using System.Collections.Generic;
public static class NameCheck {
    static Dictionary<string,object> baseline = new Dictionary<string,object>();
    public static void Reset(){baseline.Clear();}
    public static int Count(string id, object incoming, bool save) {
        if(save){baseline.Add(id,incoming);return 0;}
        var old = baseline[id];
        if(!(old is object[,])) return object.Equals(old,incoming)?0:1;
        var a = (object[,])old;
        var b = (object[,])incoming;
        if(a.GetLength(0)!=b.GetLength(0)||a.GetLength(1)!=b.GetLength(1))
            throw new Exception("Range shape changed");
        int n=0;
        for(int r=1;r<=a.GetLength(0);r++) for(int c=1;c<=a.GetLength(1);c++)
            if(!object.Equals(a[r,c],b[r,c]))n++;
        return n;
    }
}
