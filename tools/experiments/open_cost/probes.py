"""Diagnostic-only contrasts for the five pinned repaired workbooks. Never publish probes."""
import argparse
import csv
import hashlib
from html import escape
from pathlib import Path
import re
import subprocess
import xml.etree.ElementTree as ET
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from inventory import (BLANK, BOOK, CHAIN, DEFAULT, FORMULA, LINK, NAME, RELS, SAMPLES,
                       SHEET, digest, name_kind, write_csv)
from rows import GROUPS5, layout5, rows20

TYPES = "[Content_Types].xml"
REF = re.compile(rb"\[(\d+)\]([^!<>]{1,150})!")
EXT_ROW = re.compile(rb"<row\b[^>]*(?:/>|(?<!/)>.*?</row>)", re.S)
ENGINE = {"CURRENT": [], "DEAD": ["--include", "dead-names"],
          "UNUSED": ["--include", "unused-names"],
          "BOTH": ["--include", "dead-names,unused-names"]}
KINDS = {"TEXT": "text", "ARRAY": "array", "BROKEN": "broken"}
TRIM = {"TRIM", "TRIMSLIM", "TRIMWRAP"}
SLIM = {"SLIM", "TRIMSLIM"}
SHELL = {"META", "SHELL"}
ALL_11 = set(range(1, 49))
OTHER = ALL_11 - {9, 10, 12, 37} - set(range(20, 30))
SPARSE = {"ONLY34": "EMPTY", "ROW34": "EMPTY", "BLANK34": "EMPTY", "ONE34": "EMPTY",
          "ROWS34": "EMPTY", "PLAIN34": "EMPTY", "META34": "META", "SHELL34": "SHELL"}
STYLES = "xl/styles.xml"
MASKS = {"XFEARLY", "XFMID", "XF32", "XFLATE", "XFREST", "XFOTHER", "EXCEPT32"}
FORMAT = {"COUNT11", "FACE11", "FONT11", "BASEXF11", "NUMBER11", "ALIGN11", "WRAP11",
          "PAINT11", "SAME11", "NOWRAP", "NOSHRINK"} | MASKS
HEIGHT = {"PIN34", "PIN32", "PINREST", "STORED34", "ADDHT34"}
PLAIN = {"PLAINSMALL": OTHER, "PLAIN12": {12}, "PLAIN37": {37}, "PLAINALL": ALL_11}
CELL_STYLE = re.compile(rb'(<c [^>]*?) s="\d+"')
TARGETS = {"NO12": {12}, "NO37": {37}, "NO12_37": {12, 37},
           "NO10_15": {10, 15}, "NO10": {10}, "NO15": {15}, "NOOTHER": OTHER}
REST = {"REST": {10, 15}, "REST10": {10}, "REST15": {15},
        "REST12": {12}, "ONLY12": ALL_11 - {12}, "REST34": OTHER}
NO_CHAIN = {"NOCHAIN", "CACHE", "EMPTY", "NO3"} | set(TARGETS) | set(REST) | SHELL
DROP = {"EMPTY12": {12}, "EMPTY37": {37}, "EMPTY12_37": {12, 37}, "EMPTY20": set(range(20, 30)),
        "EMPTY9_10": {9, 10}, "ONLYPAIR": ALL_11 - {12, 37},
        "OTHER34": OTHER, "FIRST8": set(range(1, 9)), "ACTIVE7": {7},
        "MID8": {11} | set(range(13, 20)), "NEXT7": set(range(30, 37)),
        "LAST11": set(range(38, 49))}
SIZE12 = {"EDGE12", "WIDE12", "BLANK12"}
TAIL20 = {"ROWS20", "CELLS20"}
FORM11 = {"ARRAY12": (12, (b't="array"',), 20945),
          "SHARED12": (12, (b't="shared"',), 303314),
          "XLOOK37": (37, (b"XLOOKUP(",), 12441),
          "IFS37": (37, (b"SUMIFS(", b"COUNTIFS("), 13393)}
LOOKUP = {"LOCAL3", "BOUND3", "KEY3", "CONST3"}
GROUPS = (set(ENGINE) | set(KINDS) | NO_CHAIN | LOOKUP | GROUPS5 | set(DROP) | TAIL20 | set(FORM11) | set(SPARSE)
          | TRIM | SLIM | SIZE12 | FORMAT | HEIGHT | set(PLAIN) | {"PACK", "BLANKS", "LINKROWS"})
V3 = re.compile(rb'(<f>VLOOKUP\([A-Z]+\d+,)(\[3\][^!<>]+!)(\$B):(\$[BC])(,[12],0\)</f>)')


def lookup_contrast(data, group, target):
    """Keep formula count, existing chain and cached v. Semantics change."""
    def change(m):
        start, qualifier, left, right, end = m.groups()
        if group in ("KEY3", "CONST3"):
            expr = start[len(b"<f>VLOOKUP("):-1] if group == "KEY3" else b"0"
            return b"<f>" + expr.ljust(len(m[0])-7) + b"</f>"
        if group == "LOCAL3":
            qualifier = target.rjust(len(qualifier))
        else:
            left += b"$1"
            right += b"$338"
        return start + qualifier + left + b":" + right + end
    result, count = V3.subn(change, data)
    removed = count if group in ("KEY3", "CONST3") else 0
    assert count == data.count(b"[3]") and result.count(b"VLOOKUP(") == data.count(b"VLOOKUP(") - removed
    if group != "BOUND3":
        assert len(result) == len(data)
    return result


def link_references(z):
    """Only a diagnostic. A lexical scan cannot establish that a cache is unused."""
    refs = {}
    for p in z.namelist():
        if p.endswith(".xml") and not p.startswith("xl/externalLinks/"):
            for match in REF.finditer(z.read(p)):
                title = match[2].removesuffix(b"'").replace(b"''", b"'")
                refs.setdefault(int(match[1]), set()).add(title)
    return refs


def slim(data, refs):
    if b"<definedName " in data or b"<sheetNames>" not in data or b"<sheetDataSet>" not in data:
        return data
    head, rest = data.split(b"<sheetNames>")
    names, rest = rest.split(b"</sheetNames>")
    middle, rest = rest.split(b"<sheetDataSet>")
    body, end = rest.split(b"</sheetDataSet>")
    titles = list(re.finditer(rb'<sheetName val="([^"]*)"/>', names))
    blocks = list(re.finditer(rb'<sheetData sheetId="(\d+)"[^>]*(?:/>|(?<!/)>.*?</sheetData>)', body, re.S))
    assert b"".join(t[0] for t in titles) == names and b"".join(b[0] for b in blocks) == body
    assert len(titles) == len(blocks)
    if not refs <= {t[1] for t in titles}:
        return data
    keep, items = [], []
    for k, (t, b) in enumerate(zip(titles, blocks, strict=True)):
        assert int(b[1]) == k
        if t[1] in refs or not b[0].endswith(b"/>") or k == 0:
            items.append(re.sub(rb'sheetId="\d+"', b'sheetId="%d"' % len(keep), b[0], count=1))
            keep.append(t[0])
    result = (head + b"<sheetNames>" + b"".join(keep) + b"</sheetNames>" + middle
              + b"<sheetDataSet>" + b"".join(items) + b"</sheetDataSet>" + end)
    assert result.count(b"<cell ") == data.count(b"<cell ")
    return result


def worksheet(data, idx, group):
    if idx == 12 and group == "EDGE12":
        first = data.rindex(b'<row r="1048522"')
        last = data.index(b'</sheetData>', first)
        assert data[first:last].endswith(b'<c r="AF1048522" s="1397"/></row>')
        result = (data[:first] + data[last:]).replace(b'A1:XFC1048522', b'A1:XFC20979')
        assert b'1048522' not in result
    elif idx == 12 and group == "WIDE12":
        # Keep the filter, rows, spans and dimension fixed. Only the distant self-closing cells differ.
        result, count = re.subn(rb'<c r="[A-Z]{3}\d+"[^>]*/>', b'', data)
        assert count == 313620
    elif group == "BLANKS" or (idx == 12 and group == "BLANK12"):
        result, n = BLANK.subn(b"", data)
        assert n == data.count(b"<c ") - data.count(b"</c>")
    elif group in GROUPS5 and idx == 5:
        result = layout5(data, group)
    elif group in TAIL20 and 20 <= idx <= 29:
        result = rows20(data, group)
    elif group == "EMPTY" or idx in REST.get(group, set()) or idx in DROP.get(group, set()):
        if b"<sheetData/>" in data:
            return data
        first = data.index(b"<sheetData>")
        last = data.index(b"</sheetData>", first) + len(b"</sheetData>")
        return data[:first] + b"<sheetData/>" + data[last:]
    elif group == "CACHE" or group in REST or idx in TARGETS.get(group, set()):
        result, n = FORMULA.subn(b"", data)
        assert n == sum(data.count(t) for t in (b"<f>", b"<f ", b"<f/>"))
    elif group in FORM11 and idx == FORM11[group][0]:
        _, tokens, expected = FORM11[group]
        def remove(m):
            if any(token in m[0] for token in tokens):
                if idx == 37:
                    assert b't="shared"' not in m[0] and re.search(rb"\[\d+\]", m[0])
                return b""
            return m[0]
        result = FORMULA.sub(remove, data)
        assert data.count(b"<f") - result.count(b"<f") == expected
    elif group == "NO3" and idx in (6, 8, 9, 10, 15):
        def strip3(match):
            text = match[1] or b""
            return b"" if b"[3]" in text and b"VLOOKUP(" in text else match[0]
        result = FORMULA.sub(strip3, data)
    else:
        return data
    assert data.count(b"<v>") == result.count(b"<v>")
    assert data.count(b"</c>") == result.count(b"</c>")
    return result


def wrap_masks(z):
    """Partition wrap-enabled formats by explicit use in the four small-sheet groups."""
    xfs = ET.fromstring(z.read(STYLES)).find("{*}cellXfs")
    wrap = {i for i, xf in enumerate(xfs) if xf.find('{*}alignment[@wrapText="1"]') is not None}
    buckets = {}
    for key, group in zip(("XFEARLY", "XFMID", "XF32", "XFLATE"),
                          ("FIRST8", "MID8", "NEXT7", "LAST11"), strict=True):
        used = set()
        for idx in DROP[group]:
            data = z.read(f"xl/worksheets/sheet{idx}.xml")
            used.update(map(int, re.findall(rb'<c [^>]*? s="(\d+)"', data)))
        buckets[key] = used & wrap
    unique = {k: v - set.union(*(ids for g, ids in buckets.items() if g != k))
              for k, v in buckets.items()}
    unique["XFREST"] = wrap - set.union(*unique.values())
    assert sum(map(len, unique.values())) == len(wrap) == 429
    assert unique["XF32"] == {510, 537, 541}
    unique["XFOTHER"] = set.union(*buckets.values())
    unique["EXCEPT32"] = wrap - unique["XF32"]
    return unique


def styles11(data, group, mask=None):
    """One attribute family at a time. These are intentionally not equivalent formats."""
    if group in ("NOWRAP", "NOSHRINK"):
        key = b"wrapText" if group == "NOWRAP" else b"shrinkToFit"
        before, rest = data.split(b"<cellXfs ")
        xfs, after = rest.split(b"</cellXfs>")
        changed = xfs.replace(b' ' + key + b'="1"', b' ' + key + b'="0"')
        assert len(changed) == len(xfs) and changed != xfs
        return before + b"<cellXfs " + changed + b"</cellXfs>" + after
    head, rest = data.split(b'<cellXfs count="1995">')
    xfs, tail = rest.split(b"</cellXfs>")
    assert xfs.count(b"<xf ") == 1997
    n = 1995
    if group in MASKS:
        records = re.findall(rb'<xf [^>]*(?:/>|(?<!/)>.*?</xf>)', xfs, flags=re.S)
        assert len(records) == 1997 and b"".join(records) == xfs
        for idx in mask:
            assert records[idx].count(b' wrapText="1"') == 1
            records[idx] = records[idx].replace(b' wrapText="1"', b' wrapText="0"')
        xfs = b"".join(records)
    elif group == "COUNT11":
        n = 1997
    elif group == "FACE11":
        head, edits = re.subn(rb'<name val="[^"]*"/>', b'<name val="Arial"/>', head)
        assert edits == 287
    elif group == "SAME11":
        first = re.match(rb'<xf [^>]*/>', xfs)[0]
        xfs = first * 1997
    elif group == "ALIGN11":
        xfs = re.sub(rb'<alignment\b[^>]*/>', b'', xfs)
        assert b"<alignment" not in xfs
    else:
        keys = {"FONT11": (b"fontId",), "BASEXF11": (b"xfId",), "NUMBER11": (b"numFmtId",),
                "PAINT11": (b"fillId", b"borderId"), "WRAP11": (b"wrapText", b"shrinkToFit")}
        for key in keys[group]:
            xfs = re.sub(b" " + key + rb'="\d+"', b" " + key + b'="0"', xfs)
    result = head + (b'<cellXfs count="%d">' % n) + xfs + b"</cellXfs>" + tail
    assert len(ET.fromstring(result).find("{*}cellXfs")) == 1997
    return result


ROW_HEIGHT = re.compile(rb' (?:ht|customHeight)="[^"]+"')
ROW_RECORD = re.compile(rb'<row ([^>]*?)(?<!/)>(.*?)</row>', re.S)


def fixed_height(data, idx, group, wrapped):
    """Change only ht/customHeight on auto-height rows with an explicitly wrapped cell."""
    if (idx not in OTHER or (group == "PIN32" and idx not in (32, 33, 34))
            or (group == "PINREST" and idx in (32, 33, 34))):
        return data
    default = re.search(rb'<sheetFormatPr [^>]*defaultRowHeight="([^"]+)"', data)[1]

    def edit(m):
        header = m[1]
        if b'customHeight="1"' in header or not any(
                int(x) in wrapped for x in re.findall(rb'<c [^>]*? s="(\d+)"', m[2])):
            return m[0]
        if b' ht="' not in header:
            if group == "STORED34":
                return m[0]
            header += b' ht="' + default + b'"'
        if group != "ADDHT34":
            header = header.replace(b' customHeight="0"', b'') + b' customHeight="1"'
        return b"<row " + header + b">" + m[2] + b"</row>"
    return ROW_RECORD.sub(edit, data)


def sparse_sheet(data, idx, group):
    """From EMPTY/META/SHELL, put back only the 33 non-empty sheets of the 34-sheet subgroup."""
    if idx not in OTHER or b"<sheetData/>" in data:
        return worksheet(data, idx, "EMPTY")
    cached = worksheet(data, idx, "CACHE")
    if group in ("ONLY34", "META34", "SHELL34"):
        return cached
    start, rest = cached.split(b"<sheetData>")
    cells, end = rest.split(b"</sheetData>")
    if group == "ROWS34":
        # Drop cell records, retain original row attributes.
        cells = re.sub(rb'<c [^>]*(?:/>|(?<!/)>.*?</c>)', b'', cells, flags=re.S)
        assert b"<c " not in cells and b"<v>" not in cells
        assert cells.count(b"<row ") == data.count(b"<row ")
    elif group == "PLAIN34":
        cells = CELL_STYLE.sub(rb"\1", cells)
        assert not re.search(rb'<c [^>]* s="', cells)
        assert cells.count(b"<c ") == data.count(b"<c ")
    else:
        # Keep the sheet's existing dimension and use its top left corner.
        ref = re.search(rb'<dimension ref="([A-Z]+)(\d+)', data)
        row, addr = ref[2], ref[1] + ref[2]
        cells = b'<row r="%s"/>' % row
        if group == "BLANK34":
            cells = b'<row r="%s"><c r="%s"/></row>' % (row, addr)
        elif group == "ONE34":
            cells = b'<row r="%s"><c r="%s"><v>1</v></c></row>' % (row, addr)
        else:
            assert group == "ROW34"
    return start + b"<sheetData>" + cells + b"</sheetData>" + end


def patch(part, data, group, refs, target=None):
    if group == "TRIMWRAP" and part == STYLES:
        return styles11(data, "NOWRAP")
    if group in FORMAT and part == STYLES:
        return styles11(data, group, target)
    if group in HEIGHT and (m := SHEET.fullmatch(part)):
        return fixed_height(data, int(m[1]), group, target)
    if group in PLAIN and (m := SHEET.fullmatch(part)) and int(m[1]) in PLAIN[group]:
        return CELL_STYLE.sub(rb"\1", data)
    if group in SPARSE:
        if m := SHEET.fullmatch(part):
            return sparse_sheet(data, int(m[1]), group)
        group = SPARSE[group]
    if group in SHELL and part == BOOK:
        # Some built-ins also refer to external sources. Keep exactly the same
        # local built-ins in META and SHELL so links can be removed independently.
        def local_builtin(m):
            keep = name_kind(*m.groups()) == "reserved" and not re.search(rb"\[\d+\]", m[2])
            return m[0] if keep else b""
        data = NAME.sub(local_builtin, data)
        if group == "SHELL":
            data, n = re.subn(rb"<externalReferences>.*?</externalReferences>", b"", data, flags=re.S)
            assert n == 1 and not REF.search(data)
        return data
    if group == "SHELL" and part in (RELS, TYPES):
        data = re.sub(rb'<(?:Relationship|Override) [^>]*externalLink\d+\.xml"[^>]*/>', b"", data)
        assert b"/externalLink" not in data
    if group in NO_CHAIN and part in (RELS, TYPES):
        return re.sub(rb'<(?:Relationship|Override) [^>]*calcChain\.xml"[^>]*/>', b"", data)
    if group in KINDS and part == BOOK:
        return NAME.sub(lambda m: b"" if name_kind(*m.groups()) == KINDS[group] else m[0], data)
    if group in TRIM and part == BOOK:
        return NAME.sub(lambda m: m[0] if name_kind(*m.groups()) == "reserved" else b"", data)
    if m := SHEET.fullmatch(part):
        if group in LOOKUP and int(m[1]) in (6, 8, 9, 10, 15):
            return lookup_contrast(data, group, target)
        return worksheet(data, int(m[1]), "EMPTY" if group in SHELL else group)
    if m := LINK.fullmatch(part):
        if group == "LINKROWS":
            result = EXT_ROW.sub(b"", data)
            assert b"<cell " not in result
            return result
        if group in SLIM:
            return slim(data, refs.get(int(m[1]), set()))
    return data


def verify(z, dest, sample, group):
    differences = set()
    base_group = SPARSE.get(group, group)
    with ZipFile(dest) as new:
        expected = set(z.namelist())
        if base_group in NO_CHAIN:
            expected.discard(CHAIN)
        if base_group == "SHELL":
            expected = {p for p in expected if not p.startswith("xl/externalLinks/")}
        assert expected == set(new.namelist())
        delta = dict(changed_parts=0, names_removed=0, link_sheets_removed=0, link_cells_removed=0,
                     rows_removed=0, cells_removed=0, formulas_removed=0, chain_removed=0)
        if CHAIN in z.namelist() and CHAIN not in new.namelist():
            delta["chain_removed"] = 1
            for p in RELS, TYPES:
                assert b"calcChain.xml" not in new.read(p)
        if base_group == "SHELL":
            for part in z.namelist():
                if LINK.fullmatch(part):
                    xml = z.read(part)
                    delta["link_sheets_removed"] += xml.count(b"<sheetName ")
                    delta["link_cells_removed"] += xml.count(b"<cell ")
        for part in new.namelist():
            before, after = z.read(part), new.read(part)
            if before == after:
                continue
            differences.add(part)
            if part == BOOK:
                assert group in KINDS or base_group in SHELL or group in TRIM or group in ("DEAD", "UNUSED", "BOTH")
                base = NAME.sub(b"", before)
                if base_group == "SHELL":
                    base = re.sub(rb"<externalReferences>.*?</externalReferences>", b"", base, flags=re.S)
                assert base == NAME.sub(b"", after)
                delta["names_removed"] = before.count(b"<definedName ") - after.count(b"<definedName ")
            elif part == STYLES:
                assert group == "TRIMWRAP" or (group in FORMAT and (sample == 11 or group == "NOWRAP"))
            elif LINK.fullmatch(part):
                assert group in SLIM or group == "LINKROWS"
                delta["link_sheets_removed"] += before.count(b"<sheetName ") - after.count(b"<sheetName ")
                delta["link_cells_removed"] += before.count(b"<cell ") - after.count(b"<cell ")
            elif m := SHEET.fullmatch(part):
                idx = int(m[1])
                if group == "BLANKS" or group in GROUPS5 or group in TAIL20 or group in SIZE12:
                    # Compare all populated cell records in order, including formulas, types and values.
                    def populated(xml):
                        h = hashlib.sha256()
                        for item in re.finditer(rb"<c [^>]+(?<!/)>.*?</c>", xml, re.S):
                            h.update(item[0])
                        return h.digest()
                    assert populated(before) == populated(after)
                elif group in HEIGHT:
                    assert idx in OTHER and ROW_HEIGHT.sub(b"", before) == ROW_HEIGHT.sub(b"", after)
                    ET.fromstring(after)
                elif group in PLAIN:
                    assert idx in PLAIN[group]
                    assert CELL_STYLE.sub(rb"\1", before) == after
                    assert not re.search(rb'<c [^>]* s="', after)
                elif group in SPARSE:
                    assert not FORMULA.search(after)
                    if idx not in OTHER:
                        assert b"<sheetData/>" in after
                    else:
                        assert before.split(b"<sheetData>")[0] == after.split(b"<sheetData>")[0]
                        assert before.split(b"</sheetData>")[1] == after.split(b"</sheetData>")[1]
                        ET.fromstring(after)
                elif group in SHELL:
                    assert b"<sheetData/>" in after
                elif group in DROP:
                    assert idx in DROP[group] and b"<sheetData/>" in after
                elif group != "EMPTY" and idx not in REST.get(group, set()):
                    assert group in NO_CHAIN or group in LOOKUP or group in FORM11
                    assert FORMULA.sub(b"", before) == FORMULA.sub(b"", after)
                delta["rows_removed"] += before.count(b"<row ") - after.count(b"<row ")
                delta["cells_removed"] += before.count(b"<c ") - after.count(b"<c ")
                delta["formulas_removed"] += sum(before.count(t) - after.count(t)
                                                 for t in (b"<f>", b"<f ", b"<f/>"))
            else:
                assert base_group in NO_CHAIN and part in (TYPES, RELS)
        delta["changed_parts"] = len(differences) + len(set(z.namelist()) - expected)
        if group in ("CURRENT", "PACK"):
            assert not differences
        else:
            assert differences, (sample, group)
        if group in FORMAT:
            assert differences == {STYLES}
        if group == "NO3":
            assert delta["formulas_removed"] == 1209697
        if group in LOOKUP:
            assert delta["formulas_removed"] == 0 and len(differences) == 5
        if group == "NOCHAIN":
            assert differences == {TYPES, RELS}
        if group in SLIM:
            assert delta["link_cells_removed"] == 0
    return dict(sample=sample, group=group, bytes=dest.stat().st_size, sha256=digest(dest), **delta)


def make(root, sample, group):
    source = root / "inputs" / f"workbook{sample}.xlsx"
    dest = root / group / source.name
    dest.parent.mkdir(exist_ok=True)
    if dest.exists():
        raise FileExistsError(dest)
    with ZipFile(source) as z:
        if (group in FORMAT and group != "NOWRAP") or group in PLAIN or group in HEIGHT:
            assert sample == 11
        if group in DROP or group in TAIL20 or group in FORM11 or group in SIZE12 or group in SPARSE:
            assert sample == 11 and CHAIN not in z.namelist()
        if group in GROUPS5:
            assert sample == 15
        if group in ENGINE:
            exe = root / "xlfix.exe"
            original = Path("sample") / source.name
            with (root / "inputs/repaired.csv").open(encoding="utf-8-sig") as stream:
                assert digest(original) == next(r["sample_sha256"] for r in csv.DictReader(stream)
                                                if r["file"] == source.name)
            with dest.with_suffix(".json").open("xb") as log:
                subprocess.run([exe, "optimize", original, dest, *ENGINE[group]],
                               stdout=log, stderr=subprocess.PIPE, check=True)
        else:
            refs = link_references(z) if group in SLIM else {}
            target = None
            if group in MASKS:
                target = wrap_masks(z)[group]
            if group in HEIGHT:
                styles = ET.fromstring(z.read(STYLES)).find("{*}cellXfs")
                target = {i for i, xf in enumerate(styles) if xf.find('{*}alignment[@wrapText="1"]') is not None}
                assert len(target) == 429
            if group == "LOCAL3":
                assert sample == 13
                title = ET.fromstring(z.read(BOOK)).find("{*}sheets")[4].get("name")
                target = ("'" + escape(title.replace("'", "''"), quote=False) + "'!").encode()
            with ZipFile(dest, "x") as output:
                for part in z.namelist():
                    if group in NO_CHAIN and part == CHAIN:
                        continue
                    if SPARSE.get(group, group) == "SHELL" and part.startswith("xl/externalLinks/"):
                        continue
                    data = patch(part, z.read(part), group, refs, target)
                    output.writestr(ZipInfo(part), data, compress_type=ZIP_DEFLATED, compresslevel=1)
                    del data
        result = verify(z, dest, sample, group)
    if group in TRIM:
        # Check both variables in the 2x2 test independently. Scan SLIM on the full original.
        other = {"TRIMSLIM": "SLIM", "TRIMWRAP": "NOWRAP"}.get(group, "PACK")
        with ZipFile(dest) as trial, ZipFile(root/"BOTH"/source.name) as both, ZipFile(root/other/source.name) as ctrl:
            for p in trial.namelist():
                assert trial.read(p) == (both if p == BOOK else ctrl).read(p)
    if group in SPARSE:
        with ZipFile(dest) as trial, ZipFile(root/SPARSE[group]/source.name) as base:
            assert trial.namelist() == base.namelist()
            for part in trial.namelist():
                match = SHEET.fullmatch(part)
                if not match or int(match[1]) not in OTHER:
                    assert trial.read(part) == base.read(part)
        if group in ("META34", "SHELL34"):
            with ZipFile(dest) as trial, ZipFile(root/"ONLY34"/source.name) as data:
                assert all(trial.read(p) == data.read(p) for p in trial.namelist() if SHEET.fullmatch(p))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=DEFAULT)
    parser.add_argument("--samples", type=int, choices=SAMPLES, nargs="+", required=True)
    parser.add_argument("--groups", choices=sorted(GROUPS), nargs="+", required=True)
    parser.add_argument("--log", required=True)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Do not disable validation with -O")
    root = args.root
    log = root / f"changes-{args.log}.csv"
    if log.exists():
        raise FileExistsError(log)
    with (root / "books.csv").open(encoding="utf-8-sig") as stream:
        expected = {int(r["sample"]): r["sha256"] for r in csv.DictReader(stream)}
    changes = []
    for sample in args.samples:
        assert digest(root / "inputs" / f"workbook{sample}.xlsx") == expected[sample]
        for group in args.groups:
            result = make(root, sample, group)
            changes.append(result)
            print(sample, group, result["bytes"], result["changed_parts"], flush=True)
    write_csv(log, changes)


if __name__ == "__main__":
    main()
