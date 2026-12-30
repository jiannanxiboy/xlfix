"""Out-of-sample XLSX fixtures. Test inputs only, never sources of example results."""
import argparse
from io import BytesIO
from zipfile import ZipFile, ZIP_DEFLATED

from build import LAB, put

CASES = LAB / "cases"
N = 50000
MODERATE = 4000
SHAPES = ("simple","running","mixed","varied","ledger","values")


def shape_book(kind="mixed", rows=N, *, folder=CASES):
    """A high formula-to-data ratio, including expressions with zero function calls."""
    import xlsxwriter
    target = folder / f"{kind}.xlsx"
    target.parent.mkdir(parents=True, exist_ok=True)
    template = BytesIO()
    wb = xlsxwriter.Workbook(template, {"in_memory":True})
    for name in ("Summary", "Monthly 1", "Data", "O'Brien"):
        sh=wb.add_worksheet(name)
        sh.write_number("A1", 1)
    wb.close()
    with ZipFile(template) as src, ZipFile(target,"w",compression=ZIP_DEFLATED,compresslevel=4) as out:
        for part in src.namelist():
            block=src.read(part)
            if part!="xl/worksheets/sheet1.xml":
                out.writestr(part,block)
                continue
            start=block[:block.index(b"<sheetData>")+11].replace(b'ref="A1"',f'ref="A1:J{rows}"'.encode())
            end=block[block.index(b"</sheetData>"):]
            with out.open(part,"w") as dest:
                dest.write(start)
                batch=bytearray()
                for r in range(1,rows+1):
                    x=1+(r*31)%50000
                    if kind=="mixed":
                        expr=(
                            f"'Monthly 1'!A{r}+Data!B{r}",
                            f"SUMPRODUCT((Data!$A$1:$A$50000=A{r})*Data!$B$1:$B$50000)",
                            f"MAX('O''Brien'!$C:$C,A{r})",
                            f"IFERROR(AVERAGE(Data!$2:$4),A{r})",
                            f"INDIRECT(&quot;A&quot;&amp;ROW())+A{r}",
                            f"ROUND(A{r}*B{r}+C{r},2)",
                            f"MIN(Summary!A{r},A{r})",
                            f"SUM(Data!B1:B{x})",
                            f'SUM(A{r},B{r},C{r})',
                            f'LOG10(MAX(1,G{r}))'
                        )
                    elif kind=="varied":
                        expr=tuple(f"MAX({x},SUMPRODUCT(Data!{c}{r}:{c}{x},'Monthly 1'!{c}{r}:{c}{x}))+{k}"
                                   for k,c in enumerate("ABCDEFGHIJ"))
                    elif kind=="running":
                        expr=tuple(f"MAX(Data!${c}$1:{c}{r})" for c in "ABCDEFGHIJ")
                    elif kind=="ledger":
                        expr=(None,)*8+(f"Data!C{r}*B{r}",f"SUM(A{r}:I{r})")
                    elif kind=="values":
                        expr=(None,)*10
                    elif kind=="simple":
                        expr=tuple(f"Data!{c}{r}+1" for c in "ABCDEFGHIJ")
                    else:
                        raise ValueError(kind)
                    body="".join(f'<c r="{c}{r}"><f>{f}</f><v>1</v></c>' if f is not None else
                                 f'<c r="{c}{r}"><v>{(x*ord(c))%1031}</v></c>' for c,f in zip("ABCDEFGHIJ",expr,strict=True))
                    batch.extend(f'<row r="{r}">{body}</row>'.encode())
                    if len(batch)>1<<20:
                        dest.write(batch)
                        batch.clear()
                dest.write(batch)
                dest.write(end)
    return target


def cases():
    """Tricky syntax examples with hand-labeled expectations."""
    import openpyxl
    from openpyxl.worksheet.table import Table
    wb=openpyxl.Workbook()
    sh=wb.active
    sh.title="Calc"
    data=wb.create_sheet("New '24")
    data.append(["Amount","Price"])
    data.append([2,30])
    data.add_table(Table(displayName="Orders",ref="A1:B2"))
    wb.create_sheet("TWO")["A1"]=1
    for r,f in enumerate([
        "'New ''24'!A2+TWO!B5+'New ''24'!A2",
        "SUM('New ''24'!$A$1:$B$2)",
        "ROUND(AVERAGE(Two!$A:$C),2)",
        "Calc!Z2 + $A$1",
        "MIN($1:$12)",
        "SUM(Orders[Amount])",
        'INDIRECT("TWO!B:B")',
        "OFFSET(C2,1,0)",
        'IF(TRUE,"[8]Test!A1","Data!$D:$F")',
        "LOG10(200)+PI()",
        "_xlfn._xlws.FILTER(TWO!A2:B499,TWO!A2:A499>0)",
        "FxLater_2030(TWO!A1,ABS(-3))",
        "IFERROR(1/A1,0)",
        "TWO!A1#",
        "SUM('[2]Outside'!A:A)+[1]Data!$M$77",
        "'[3]Offline'!Z1+[3]Offline!Z1",
        "TWO!A1+Calc!C3",
        'SUM(Orders[Price]) + LEN("He said ""TWO!A1""")'
    ],1):
        sh.cell(r,1,"="+f)
    stream=BytesIO()
    wb.save(stream)
    path=CASES/"syntax.xlsx"
    put(path,stream.getvalue())
    return path


def check(key,sheets,expected_rows=N):
    main=sheets[0]
    ref=main["refs"]
    if 'large_areas' in main:
        n=main['large_areas']
        if 'large_bounds' in ref:
            bounds=ref['large_bounds']
            assert 0<=bounds<=1024
            if not n:
                assert bounds==0
            if key in ('running','mixed','varied') and n>=20000:
                assert bounds==1024
        assert n<=ref['groups'].get('area',{}).get('n',0)
        if key in ('syntax','simple','values','ledger'):
            assert n==0
        if key=='running' and main["coverage"]=="full":
            assert n==10*max(0,main['rows']-9999)
        if key=='mixed':
            # At least the two 50,000-row ranges in one formula per row.
            assert n>=main['rows']
    values={k:v["n"] for k,v in ref["groups"].items() if k!="other"}
    if "other" in ref["groups"]:assert ref["groups"]["other"]["n"]==ref["other"]
    assert main["index"]==1 and main["coverage"] in ("full","sampled")
    assert not main["vertical"] and main["formulas"]==main["bodies"]
    if key=="syntax":
        assert values==dict(formula=18,area=2,columns=2,direct=13,dynamic=2,
                            external=2,multiple=6,rows=1,spill=1,structured=2)
        assert ref["other"]==7 and ref["tokens"]==20
        assert ref["largest"][0]["size"]==996
        assert all(s["coverage"]=="full" for s in sheets)
        return
    n=main["rows"]
    assert n>0 and main["cells"]==10*n
    assert main["formulas"]=={"values":0,"ledger":2*n}.get(key,10*n)
    if main["coverage"]=="full":
        assert n==expected_rows
    if key=="simple":
        assert values==dict(formula=10*n,direct=10*n)
        assert ref["other"]==ref["tokens"]==10*n
    elif key=="running":
        assert values==dict(formula=10*n,direct=10*n,area=10*n)
        assert ref["other"]==10*n
        assert ref['largest'][0]['size']==ref['largest'][2]
    elif key=="values":
        assert not values and main["content"]==10*n
    elif key=="ledger":
        assert values==dict(formula=2*n,direct=2*n,area=n,multiple=n)
        assert ref["other"]==n and ref["tokens"]==3*n and ref["largest"][0]["size"]==9
    elif key=="mixed":
        assert values==dict(formula=10*n,direct=10*n,area=2*n,columns=n,dynamic=n,multiple=7*n,rows=n)
        assert ref["other"]==5*n and ref["tokens"]==20*n
    elif key=="varied":
        assert values==dict(formula=10*n,direct=10*n,area=10*n,multiple=10*n)
        assert ref["other"]==10*n and ref["tokens"]==20*n


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rows",type=int,default=N)
    args=parser.parse_args()
    print(cases(),flush=True)
    for kind in SHAPES:
        print(shape_book(kind,args.rows),flush=True)
