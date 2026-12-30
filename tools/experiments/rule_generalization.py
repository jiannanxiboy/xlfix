"""Compare CLI edits on temporary variants of the local regression samples."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
EXE = ROOT / "target/release" / ("xlfix.exe" if os.name == "nt" else "xlfix")
WB = "xl/workbook.xml"
RELS = "xl/_rels/workbook.xml.rels"
SHEET = "xl/worksheets/sheet1.xml"
LINK = "xl/externalLinks/externalLink1.xml"
SECOND = "xl/externalLinks/externalLink2.xml"
LONG = "ThisSheetNameIsDeliberatelyLongerThanThirtyOneCharacters"


def sample(i):
    with ZipFile(ROOT / f"sample/workbook{i}.xlsx") as z:
        return {p: z.read(p) for p in z.namelist()}


def change(parts, path, old, new):
    if old.encode() not in parts[path]:
        raise ValueError(f"Missing input pattern in {path}: {old}")
    return {**parts, path: parts[path].replace(old.encode(), new.encode())}


def cli(*args):
    result = subprocess.run([EXE, *args], capture_output=True)
    if result.returncode:
        raise RuntimeError(result.stderr.decode().splitlines()[-1])
    return json.loads(result.stdout)


def run(label, parts, mode="repair", *flags):
    with TemporaryDirectory() as tmp:
        src, out = Path(tmp) / "input.xlsx", Path(tmp) / "output.xlsx"
        with ZipFile(src, "w") as z:
            for path, data in parts.items():
                z.writestr(path, data)
        result = cli(mode, src, out, *flags)
        actions = [f"{a['rule']}={a['count']}" for a in result["actions"]]
        print(f"{label:29}", ", ".join(actions) or "-")
        with ZipFile(out) as z:
            return {p: z.read(p) for p in (WB, SHEET, LINK) if p in parts}


def repairs():
    one, three = sample(1), sample(3)
    run("1 original", one)
    run("1 address B2", change(one, WB, "#REF!A1", "#REF!B2"))
    run("1 other long name", change(one, SECOND, LONG, "X" * len(LONG)))
    with TemporaryDirectory() as tmp:
        src, plan, out = ROOT / "sample/workbook1.xlsx", Path(tmp) / "plan.json", Path(tmp) / "out.xlsx"
        selection = cli("plan", src, "repair")
        selection["actions"] = [a for a in selection["actions"] if a["rule"] == "name-ref"]
        plan.write_text(json.dumps(selection), encoding="utf-8")
        cli("apply", src, plan, out)
        with ZipFile(out) as z:
            print("  after name-ref only:", z.read(SHEET).count(b"<f>="), "leading =, long title:",
                  LONG.encode() in z.read(SECOND), "repair actions:", cli("plan", out, "repair")["actions"])
    run("3 original", three)
    run("3 normalized name", change(three, WB, "#REF!A1", "#REF!"))
    run("3 formula attribute", change(three, SHEET, "<f>=", '<f t="normal">='))
    for attrs in ['copies="0" orientation="portrait"', 'orientation="portrait" copies="0"']:
        run(f"3 first {attrs.split('=')[0]}", change(three, SHEET, 'copies="0"', attrs))
    run("3 custom label", change(three, "xl/styles.xml", "CustomStyle0001", "FirstStyle"))

    six = sample(6)
    run("6 original", six)
    rels = "xl/worksheets/_rels/sheet1.xml.rels"
    run("6 renumbered control", change(change(six, rels, "rId3", "rId8"), SHEET, "rId3", "rId8"))
    other = change(six, rels, "activeX1.xml", "activeX2.xml")
    other["xl/activeX/activeX2.xml"] = six["xl/activeX/activeX1.xml"]
    result = run("6 different target", other)
    print("  control still declared:", b"<control " in result[SHEET])

    nine = sample(9)
    run("9 original", nine)
    run("9 boolean spelling", change(nine, "xl/queryTables/queryTable4.xml",
                                     'dataBound="0"', 'dataBound="false"'))
    run("9 absolute table target", change(nine, "xl/worksheets/_rels/sheet11.xml.rels",
                                          "../tables/table6.xml", "/xl/tables/table6.xml"))

    with TemporaryDirectory() as tmp:
        src = ROOT / "sample/workbook5.xls"
        print("5 original", [a["rule"] for a in cli("plan", src, "repair")["actions"]])
        data = src.read_bytes()
        add = bytes.fromhex("1e01001e020003")
        if add not in data:
            raise ValueError("Missing BIFF addition")
        variant = Path(tmp) / "swapped.xls"
        variant.write_bytes(data.replace(add, bytes.fromhex("1e02001e010003"), 1))
        try:
            print("5 swap operands", cli("plan", variant, "repair")["actions"])
        except RuntimeError as error:
            if "unsupported records in damaged XF workbook" not in str(error):
                raise
            print("5 swap operands", error)


def book(definitions, formula):
    parts = sample(1)
    wb = parts[WB].decode()
    old = wb.split("<definedNames>")[1].split("</definedNames>")[0]
    parts = change(parts, WB, old, definitions)
    parts = change(parts, SHEET, "<f>=", "<f>")
    parts = change(parts, SHEET, "RefName+A1", formula)
    return change(parts, SECOND, LONG, "Archive")


def names():
    for value, flags in [("42", ("--include", "unused-names")), ("#REF!", ("--dead-names", "small"))]:
        parts = book(f'<definedName name="Rate" localSheetId="0">{value}</definedName>', "Rate+A1")
        path = "worksheets/sheet1.xml"
        for prefix in ["", "./"]:
            result = run(f"{flags[0]} {flags[1]} {prefix or 'base'}",
                         change(parts, RELS, path, prefix + path), "optimize", *flags)
            print("  Rate definition, formula:", b'name="Rate"' in result[WB], b"Rate+A1" in result[SHEET])


def links():
    definitions = "".join(f'<definedName name="Keep_{i}">1</definedName>' for i in range(10001))
    parts = book(definitions, "[1]Other!A1")
    titles = ["Source", "Other"] + [f"Spare{i}" for i in range(498)]
    cache = "".join(f'<sheetName val="{n}"/>' for n in titles) + "</sheetNames><sheetDataSet>"
    cache += "".join(f'<sheetData sheetId="{i}"/>' for i in range(len(titles))) + "</sheetDataSet>"
    parts = change(parts, LINK, '<sheetName val="Source"/></sheetNames>', cache)
    fewer = change(parts, WB, '<definedName name="Keep_10000">1</definedName>', "")
    run("cache 10000 names", fewer, "optimize")
    run("cache newline", change(parts, LINK, "<sheetNames>", "<sheetNames>\n"), "optimize")
    for ref in ["[1]Other!A1", "&#91;1]Other!A1"]:
        result = run(f"cache {ref}", change(parts, SHEET, "[1]Other!A1", ref), "optimize")
        formula = ET.fromstring(result[SHEET]).find(".//{*}f").text
        kept = ET.fromstring(result[LINK]).findall(".//{*}sheetName")
        print("  decoded formula, Other retained:", formula, any(t.get("val") == "Other" for t in kept))

    combined = change(parts, WB, 'name="Keep_0">1', 'name="Keep_0">#REF!A1')
    combined = change(combined, LINK, 'val="Spare497"', f'val="{LONG}"')
    # The non-empty cache must survive compaction. Its cell text is not a sheet name.
    row = f'<row r="1"><cell r="A1" t="str"><v>{LONG}</v></cell></row>'
    combined = change(combined, LINK, '<sheetData sheetId="499"/>',
                      f'<sheetData sheetId="499">{row}</sheetData>')
    for mode in ["repair", "optimize"]:
        result = run(f"same part {mode}", combined, mode)
        xml = ET.fromstring(result[LINK])
        print("  title:", xml.findall(".//{*}sheetName")[-1].get("val"))
        print("  cell value:", xml.find(".//{*}v").text)


if __name__ == "__main__":
    repairs()
    names()
    links()
