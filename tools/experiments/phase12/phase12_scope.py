"""Change one feature per sample-derived shared-formula probe."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
from xml.etree import ElementTree as ET
from xml.sax.saxutils import escape
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

folder = RUNS / "phase12/probes"
sheet = 'xl/worksheets/sheet6.xml'
with ZipFile(folder/'EXT2.xlsx') as src:
    wb = src.read('xl/workbook.xml')
    names = [escape(e.get('name').replace("'","''")).encode() for e in ET.fromstring(wb).find('{*}sheets')]
    xml = src.read(sheet)
    ref = re.search(rb'<f t="shared"[^>]*>VLOOKUP\(D3,(\[3\][^!]+!\$B:\$C),2,0\)</f>',xml)[1]
    name = b'_xlfix_test_lookup'
    assert name not in wb
    marker = b'<f t="shared" ref="A3:A4" si="0">'
    for kind in ('SELF','OTHER','SHEETNAME','BOOKNAME','EXTNAME','EXTDIRECT','NORMALNAME'):
        book = wb
        head, body = xml.split(marker)
        formula, tail = body.split(b'</f>', 1)
        if kind in ('SELF','OTHER'):
            q = names[5 if kind=='SELF' else 7]
            formula = formula.replace(ref,b"'"+q+b"'!$B:$C")
        elif kind == 'EXTDIRECT':
            formula = ref.split(b'!')[0]+b'!B3'
        else:
            definition = {'EXTNAME':ref, 'BOOKNAME':b"'"+names[7]+b"'!$B:$C",
                          'SHEETNAME':b"'"+names[5]+b"'!$B:$C",'NORMALNAME':ref}[kind]
            book = wb.replace(b'</definedNames>', b'<definedName name="'+name+b'">'+definition+b'</definedName></definedNames>')
            formula = formula.replace(ref,name)
        edited = head+marker+formula+b'</f>'+tail
        if kind=='NORMALNAME':
            edited = edited.replace(marker,b'<f>').replace(b'<f t="shared" si="0"/>',b'<f>'+formula.replace(b'D3',b'D4')+b'</f>')
        assert edited != xml
        ET.fromstring(edited)
        ET.fromstring(book)
        with ZipFile(folder/(kind+'.xlsx'),'x',ZIP_DEFLATED,compresslevel=1) as out:
            for n in src.namelist():
                out.writestr(n,edited if n==sheet else book if n=='xl/workbook.xml' else src.read(n))
