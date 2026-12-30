"""Independent XML checks of the lab fixtures. No source strings in the output.
The narrow regex here is only a falsification test for the fixture grammar;
the detector uses quote-aware argument parsing, not this reference expression.
"""
import collections
import csv
from functools import lru_cache
from array import array
import json
import re
import xml.etree.ElementTree as ET
import xml.parsers.expat
import zipfile

from build import ROOT, LAB
from measure import stable, put, run, sha

DIRECT = re.compile(r"""VLOOKUP\(\$?[A-Z]+\$?\d+\s*,\s*'?\[(\d+)\][^!]+!\$?([A-Z]+)(\$\d+)?:\$?([A-Z]+)(\$\d+)?,\d+,(?:0|FALSE)\)""",re.I)
FUNCTION = re.compile(r"\b(?:SUMIFS?|COUNTIFS?|AVERAGEIFS?|MINIFS|MAXIFS)\(",re.I)


MATCH = re.compile(r"\b(?:X?MATCH)\([^,]*,\s*'?\[(\d+)\][^!]+!", re.I)


@lru_cache(None)
def ordinal(label):
    n = 0
    for letter in label:
        n = 26*n + ord(letter) - 64
    return n


def positions(cells):
    rows = []
    for column, indexes in cells.items():
        runs = []
        for index in indexes:
            if not runs or runs[-1][1]+1 != index:
                runs.append([index,index])
            else:
                runs[-1][1] = index
        start,end = max(runs,key=lambda x:x[1]-x[0])
        rows.append(dict(col=ordinal(column),n=len(indexes),start=start,end=end,
                         first=indexes[0],last=indexes[-1],runs=len(runs)))
    return rows


# Independent reference grammar for the two demo workbooks. openpyxl's formula
# tokenizer separates ranges from text and functions. This code never runs as
# part of file inspection, and retains no text, formula or sheet names on disk.
ADDR = re.compile(r"([A-Z]{1,3})([1-9]\d{0,6})", re.I)
COLS = re.compile(r"[A-Z]{1,3}:[A-Z]{1,3}", re.I)
ROWS = re.compile(r"[1-9]\d{0,6}:[1-9]\d{0,6}")
EXTERNAL = re.compile(r"^\[([1-9]\d*)\].+")
class ReferenceAudit:
    def __init__(self,names,index):
        self.names=names
        self.index=index
        self.stats=collections.Counter()
        self.functions=collections.defaultdict(collections.Counter)
        self.books=collections.Counter()
        self.targets=collections.Counter()
        self.inputs=collections.Counter()
        self.columns=collections.defaultdict(lambda:collections.defaultdict(lambda:array("I")))
        self.maximum=0
        self.large=0
        self.bounds=set()
        self.tokens=0

    def formula(self,text,col,row):
        from openpyxl.formula.tokenizer import Tokenizer
        kinds={"formula"}
        names=set()
        external=set()
        other=set()
        inputs=set()
        addresses=0
        large=False
        for tok in Tokenizer("="+text).items:
            if tok.type=="FUNC" and tok.subtype=="OPEN":
                names.add(tok.value[:-1].upper())
            if tok.subtype!="RANGE":continue
            src,_,addr=tok.value.rpartition('!')
            # An independent count per formula, using only openpyxl RANGE
            # tokens. Never count an external workbook as an editable input.
            sheet=self.names.get(src.strip("'").replace("''","'").upper()) if src else self.index
            if sheet:
                anchor=addr.partition(':')[0].upper()
                direct=re.fullmatch(r"\$?([A-Z]{1,3})\$(\d+)",anchor)
                if direct:
                    inputs.add((sheet,ordinal(direct[1]),int(direct[2])))
            addr=addr.replace("$","").upper()
            if COLS.fullmatch(addr):
                kinds.add("columns")
                a,b=addr.split(':')
                if sheet and a==b:inputs.add((sheet,ordinal(a),0))
            elif ROWS.fullmatch(addr):
                kinds.add("rows")
                a,b=addr.split(':')
                if sheet and a==b:inputs.add((sheet,0,int(a)))
            elif ":" in addr:
                a,b=map(ADDR.fullmatch,addr.split(":",1))
                if not (a and b):continue
                kinds.add("area")
                size=(abs(ordinal(a[1])-ordinal(b[1]))+1)*(abs(int(a[2])-int(b[2]))+1)
                self.maximum=max(self.maximum,size)
                large |= size>=10000
                if size>=10000 and len(self.bounds)<1024:
                    x,y,u,v=ordinal(a[1]),int(a[2]),ordinal(b[1]),int(b[2])
                    self.bounds.add((min(x,u),min(y,v),max(x,u),max(y,v)))
            elif not ADDR.fullmatch(addr):continue
            addresses+=1
            if src:
                name=src.strip("'").replace("''","'").upper()
                matched=EXTERNAL.fullmatch(name)
                if matched:
                    external.add(int(matched[1]))
                elif name in self.names and self.names[name]!=self.index:
                    other.add(self.names[name])
        self.inputs.update(inputs)
        self.tokens+=addresses
        self.large+=int(large)
        if addresses:kinds.add('direct')
        if addresses>1:kinds.add('multiple')
        if external:kinds.add("external")
        if other:kinds.add("other")
        self.books.update(external)
        self.targets.update(other)
        for key in kinds:
            self.stats[key]+=1
            self.functions[key].update(names)
        for key in ("other","external","columns","area"):
            if key in kinds:self.columns[key][col].append(row)

    def verify(self,record,totals):
        refs=record["refs"]
        expected={k:v['n'] for k,v in refs['groups'].items()}
        assert self.stats==expected,(self.index,self.stats,expected)
        assert refs["other"]==self.stats["other"]
        assert refs["tokens"]==self.tokens,(self.index,refs["tokens"],self.tokens)
        assert self.maximum==(refs.get("largest") or [{"size":0}])[0]["size"]
        assert self.large==record["large_areas"],(self.index,self.large,record["large_areas"])
        # For the two independently audited books even the lower bound is
        # exact up to the tracking cap. This is not assumed for other inputs.
        assert len(self.bounds)==refs["large_bounds"],(self.index,len(self.bounds),refs["large_bounds"])
        for key,cells in self.columns.items():
            found=sorted(positions(cells),key=lambda p:(-p["n"],p["col"]))[:6]
            assert found==refs["groups"][key]["positions"],(self.index,key)
        for key,counter in (("books",self.books),("targets",self.targets)):
            assert sorted([t["n"] for t in refs.get(key,[])])==sorted(counter.values(),reverse=True)[:8][::-1]
            for t in refs.get(key,[]):assert t["n"]==counter[t["id"]]
        for key,counts in self.functions.items():
            common=refs["groups"][key].get("common",[])
            assert [n for _,n in common]==sorted(counts.values(),reverse=True)[:3],(self.index,key)
            for name,n in common:assert counts[name]==n,(self.index,key,n)
            totals[key].update(counts)
        inputs=refs.get('inputs',[])
        assert len(inputs)<=16
        for a in inputs:
            key=a['id'],a['col'],a['row']
            assert self.inputs[key]==a['n'],(self.index,key,self.inputs[key],a['n'])
            assert a['conditional']<=a['n']
            assert 0<=a['searches']<=a['n']
            if a['searches']:
                assert a['col'] and not a['row'] and all(a['search_at'])
        assert sum(a['searches'] for a in inputs)<=record["lookup"]
        return dict(groups=dict(self.stats),tokens=self.tokens,max_area=self.maximum,inputs=inputs,
                    large_areas=self.large,large_bounds=len(self.bounds))


def audit(z, path, refs):
    n = collections.Counter()
    sources = collections.Counter()
    spots = collections.defaultdict(lambda:array("I"))
    sums = collections.defaultdict(lambda:array("I"))
    sum_calls = collections.Counter()
    bands = []
    stack = []
    attrs = {}
    text = []
    def enter(tag, attr):
        stack.append(tag)
        if tag == "row":
            attrs.update(r=int(attr["r"]), count=0, styled=True, start=None, last=0)
            n["rows"] += 1
        elif tag == "c" and stack[-2] == "row":
            attrs.update(col=attr["r"].rstrip("0123456789"), v=False, error=attr.get("t")=="e",
                         empty_style="s" in attr,content=False)
            number = ordinal(attrs["col"])
            assert number > attrs["last"]
            if attrs["start"] is None:
                attrs["start"] = number
            attrs["last"] = number
            attrs["count"] += 1
            attrs["styled"] &= "s" in attr
            n["cells"] += 1
            n["errors"] += attrs["error"]
        elif tag == "col":
            n["defined"] += 1
            n["last_start"] = max(n["last_start"], int(attr["min"]))
        elif len(stack)>1 and stack[-2]=="c" and tag in ("f","v","is"):
            if tag=="f":
                n["formulas"]+=1
                n["arrays"]+=attr.get("t")=="array"
            attrs["styled"]=False
            attrs["empty_style"]=False
            attrs["content"]=True
            text.clear()
    def chars(data):
        if stack and stack[-1] in ("v","f"):
            text.append(data)
    def leave(tag):
        stack.pop()
        if tag=="row" and attrs["styled"] and attrs["count"]:
            r=attrs["r"]
            if not bands or r>bands[-1][1]+1:
                bands.append([r,r,attrs["start"],attrs["last"],True])
            b=bands[-1]
            b[1]=r
            b[4]&=b[2]==attrs["start"] and b[3]==attrs["last"]
            b[2]=min(b[2],attrs["start"])
            b[3]=max(b[3],attrs["last"])
            b[4]&=attrs["count"]==b[3]-b[2]+1
        elif tag=="c" and stack[-1]=="row":
            n["styled_empty"]+=attrs["empty_style"]
            n["content"]+=attrs["content"]
        elif tag=="f" and stack[-1]=="c" and text:
            s="".join(text)
            n["bodies"]+=1
            refs.formula(s,attrs["col"],attrs["r"])
            calls=len(FUNCTION.findall(s))
            n["calls"]+=calls
            n["aggregates"]+=bool(calls)
            if calls:
                sums[attrs["col"]].append(attrs["r"])
                sum_calls[attrs["col"]] += calls
            m=DIRECT.search(s)
            other=MATCH.search(s)
            if m or other:
                spots[attrs["col"]].append(attrs["r"])
                sources[(m or other)[1]]+=1
                n["cross"]+=1
            if m:
                n["vertical"]+=1
                attrs["v"]=True
        elif tag=="v" and stack[-1]=="c" and attrs["error"]:
            n["na"] += "".join(text)=="#N/A"
            n["v_na"] += attrs["v"] and "".join(text)=="#N/A"
            n["v_errors"] += attrs["v"]
    parser=xml.parsers.expat.ParserCreate()
    parser.StartElementHandler=enter
    parser.EndElementHandler=leave
    parser.CharacterDataHandler=chars
    with z.open(path) as f:
        parser.ParseFile(f)
    aggregates=positions(sums)
    by_number={ordinal(k):v for k,v in sum_calls.items()}
    for row in aggregates:
        row["calls"]=by_number[row["col"]]
    return n,sources,positions(spots),aggregates,bands


def check(i):
    sample = f"workbook{i}"
    res = json.loads((LAB/"runs"/f"web-trial-{sample}.json").read_bytes())["profile"]
    with zipfile.ZipFile(ROOT/"sample"/(sample+".xlsx")) as z:
        rels = {e.get("Id"):e.get("Target") for e in ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))}
        sheets = ET.fromstring(z.read("xl/workbook.xml")).find("{*}sheets")
        assert len(res['sheets'])==len(sheets)
        details=[]
        totals=collections.defaultdict(collections.Counter)
        order={e.attrib['name'].upper():k for k,e in enumerate(sheets,1)}
        for k,(record,node) in enumerate(zip(res["sheets"],sheets),1):
            key=next(v for name,v in node.attrib.items() if name.endswith("}id"))
            path="xl/"+rels[key]
            assert record["index"]==k and record["path"]==path and record["coverage"]=="full"
            refs=ReferenceAudit(order,k)
            n,sources,spots,sums,bands=audit(z,path,refs)
            validated=refs.verify(record,totals)
            details.append(dict(sheet=k,references=validated,**n,sources=sources,positions=spots,groups=sums,
                                longest=max(bands,key=lambda a:a[1]-a[0],default=[0,0,0,0,False]),
                                pure=sum(b-a+1 for a,b,*_ in bands)))
            print(i,k,n["cells"],n["vertical"],n["v_na"],flush=True)
        assert set(res["frequent"])=={k for k,v in totals.items() if v}
        for kind,(fn,cnt) in res['frequent'].items():
            assert cnt==totals[kind][fn]==max(totals[kind].values())
    put(LAB / f"audit-{sample}.json",stable(details))
    compare(i)


def compare(i):
    data = json.loads((LAB/f"audit-workbook{i}.json").read_bytes())
    res = json.loads((LAB/"runs"/f"web-trial-workbook{i}.json").read_bytes())["profile"]
    for s,record in zip(data,res["sheets"],strict=True):
        for key in "rows cells content styled_empty formulas bodies arrays vertical cross na v_na v_errors errors calls aggregates last_start defined".split():
            assert record[key]==s.get(key,0),(i,record["index"],key,record[key],s.get(key))
        assert s["references"]["groups"]=={k:v["n"] for k,v in record["refs"]["groups"].items()}
        assert s["references"]["tokens"]==record["refs"]["tokens"]
        assert s["references"]["large_areas"]==record["large_areas"]
        assert s["references"]["large_bounds"]==record["refs"]["large_bounds"]
        assert s["references"].get("inputs",[])==record["refs"].get("inputs",[])
        assert s["sources"]==record["sources"]
        for k,rows,order in (("locations",s["positions"],"n"),("groups",s["groups"],"calls")):
            expect=sorted(rows,key=lambda a:(-a[order],a["col"]))[:16]
            actual=record[k]
            for left,right in zip(expect,actual,strict=True):
                assert all(right[key]==v for key,v in left.items()),(i,s["sheet"],k,left,right)
        f=record["formatted"]
        assert [f["start"],f["end"],record["band_left"],record["band_right"],record["band_dense"]]==s["longest"],(i,s["sheet"],s['longest'],f)
        assert f["n"]==s["pure"]
    print("Matched independent XML check",i,len(data))


def check_output(i):
    """Validation only. Intersect dense original rectangles with action bounds,
    then count what the published default copy actually kept in those regions.
    """
    path=ROOT/"repaired"/f"workbook{i}.xlsx"
    with (ROOT/"docs/repaired.csv").open(encoding="utf-8-sig") as manifest:
        row=next(r for r in csv.DictReader(manifest) if r["file"]==path.name)
    assert sha(path.read_bytes())==row["output_sha256"]
    if row["output_sha256"]==row["sample_sha256"]:
        print(i,"byte-identical to input")
        return
    data=json.loads((LAB/"runs"/f"web-trial-{path.stem}.json").read_bytes())
    original=data["profile"]
    updated=run(path,"client","trial",None)[0]["report"]["profile"]
    actions=data["original"]["optimize"]["actions"]
    areas={x["object"]:x["count"] for x in actions if x["rule"]=="blank-styles"}
    freed=sum(x["count"] for x in actions if x["rule"]=="compact-links")
    assert original["directories"]-updated["directories"]==freed
    with zipfile.ZipFile(path) as z:
        for src,dst in zip(original["sheets"],updated["sheets"],strict=True):
            for k in "index path formulas bodies arrays calls aggregates cross vertical v_na locations groups defined last_start".split():
                assert src[k]==dst[k],(i,src["index"],k)
            part=src["path"]
            assert src["cells"]-dst["cells"]==areas.get(part,0)
            if part not in areas or not src["band_dense"]:
                continue
            rect=data["original"]["display"][part]["blank_range"]
            a,b,c,d=re.fullmatch(r"([A-Z]+)(\d+):([A-Z]+)(\d+)",rect).groups()
            x1,y1,x2,y2=ordinal(a),int(b),ordinal(c),int(d)
            first,last=src["formatted"]["start"],src["formatted"]["end"]
            left,right=src["band_left"],src["band_right"]
            w=max(0,min(right,x2)-max(left,x1)+1)
            h=max(0,min(last,y2)-max(first,y1)+1)
            bound=(right-left+1)*(last-first+1)-w*h
            seen=outside=0
            with z.open(part) as f:
                for _,node in ET.iterparse(f):
                    if node.tag.endswith("}row"):
                        y=int(node.get("r"))
                        if first<=y<=last:
                            for item in node:
                                x=ordinal(item.get("r").rstrip("0123456789"))
                                if left<=x<=right and not len(item) and item.get("s"):
                                    seen+=1
                                    outside+=not (x1<=x<=x2 and y1<=y<=y2)
                        node.clear()
            assert outside==bound and seen>=bound
            print(i,src["index"],"outside action",bound,"retained in original band",seen)


def check_search_keys(i):
    """Verify retained search columns against independently tokenized arguments.
    A column used only for results is deliberately counted separately.
    """
    from openpyxl.formula.tokenizer import Tokenizer
    sample=f'workbook{i}'
    data=json.loads((LAB/'runs'/f'web-trial-{sample}.json').read_bytes())
    summary=data['profile']['sheets']
    totals=collections.Counter()
    with zipfile.ZipFile(ROOT/'sample'/(sample+'.xlsx')) as z:
        nodes=ET.fromstring(z.read("xl/workbook.xml")).find("{*}sheets")
        order={e.get('name').upper():j for j,e in enumerate(nodes,1)}
        for s in summary:
            inputs=[a for a in s['refs'].get('inputs',[]) if a.get('searches')]
            if not inputs:
                continue
            seen=collections.defaultdict(set)
            returned=collections.defaultdict(set)
            with z.open(s['path']) as file:
                for _,node in ET.iterparse(file):
                    if node.tag.endswith('}row'):
                        node.clear()
                        continue
                    if not node.tag.endswith('}c'):
                        continue
                    f=node.find('{*}f')
                    if f is None or not f.text or 'XLOOKUP(' not in f.text.upper():
                        continue
                    loc=node.get('r')
                    stack=[]
                    for t in Tokenizer('='+f.text).items:
                        if t.subtype=='OPEN':
                            stack.append([t.value.upper().split('.')[-1],['']])
                        elif t.subtype=='CLOSE':
                            name,args=stack.pop()
                            if name!='XLOOKUP(' or len(args)<3:
                                continue
                            if len(args)>4 and args[4] not in ('','0'):
                                continue
                            if len(args)>5 and args[5] not in ('','1','-1'):
                                continue
                            for ref,group in zip(args[1:3],(seen,returned)):
                                title,sep,cols=ref.replace('$','').rpartition('!')
                                sheet=order.get(title.strip("'").replace("''","'").upper()) if sep else s['index']
                                if sheet and COLS.fullmatch(cols):
                                    a,b=cols.upper().split(':')
                                    if a==b:
                                        group[sheet,ordinal(a)].add(loc)
                        elif stack:
                            if t.type=='SEP':
                                stack[-1][1].append('')
                            elif t.type!='WHITE-SPACE':
                                stack[-1][1][-1]+=t.value
            for a in inputs:
                key=(a['id'],a['col'])
                x,y=a['search_at']
                assert any(ordinal(t.rstrip('0123456789'))==x and int(re.search(r'\d+$',t)[0])==y
                           for t in seen[key])
                assert len(seen[key])==a['searches'],(i,s['index'],key,len(seen[key]),a['searches'])
                totals['keys']+=a['searches']
            for key,locations in returned.items():
                if key not in seen:
                    assert not any((a['id'],a['col'])==key for a in inputs)
                    totals['return_only']+=len(locations)
    assert totals['keys']>0 and totals['return_only']>0
    print(i,'search arguments',dict(totals))


if __name__=="__main__":
    check_search_keys(7)
    for i in (13,15):
        check(i)
        if (ROOT/"repaired"/f"workbook{i}.xlsx").exists():
            check_output(i)
