"""Exercise worker lifecycle, offline constraints and failure paths on the packaged page."""
import json
import shutil
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZIP_DEFLATED

from playwright.sync_api import sync_playwright
from verify import BASE, ROOT, OUT, MIB, Session, require, sha


def tiny(path):
    """Tightly compressed input with one optimizable blank, as in tests/size_guard.rs."""
    ns = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
    rel = 'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
    rows = "".join(f'<row r="{i}"><c r="A{i}"><v>{i}</v></c></row>' for i in range(1, 513))
    with ZipFile(path, "x", compression=ZIP_DEFLATED, compresslevel=9) as z:
        z.writestr("[Content_Types].xml",
                   '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                   '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-'
                   'officedocument.spreadsheetml.sheet.main+xml"/></Types>')
        z.writestr("_rels/.rels", '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                   '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
                   'relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>')
        z.writestr("xl/workbook.xml", f'<workbook {ns} {rel}><sheets><sheet name="First" '
                   'sheetId="1" r:id="r1"/></sheets><definedNames></definedNames></workbook>')
        z.writestr("xl/_rels/workbook.xml.rels", '<Relationships><Relationship Id="r1" '
                   'Type="urn:/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')
        z.writestr("xl/styles.xml", f'<styleSheet {ns}><cellXfs count="2"><xf/><xf/>'
                   '</cellXfs></styleSheet>')
        z.writestr("xl/worksheets/sheet1.xml", f'<worksheet {ns}><dimension ref="A1:C514"/>'
                   f'<sheetData>{rows}<row r="513"><c r="B513" s="0"/></row>'
                   '<row r="514"><c r="C514" s="1"/></row></sheetData></worksheet>')


def controls(pw, folder):
    s = Session(pw, "")
    p = s.page
    samples = BASE / "sample"
    results = {"version": s.browser.version, "html": sha(OUT)}

    def no_output(state="error"):
        s.wait(state)
        require(p.is_hidden("#download") and p.get_attribute("#download", "href") is None,
                "stale download")
        s.check_network()

    try:
        # No workbook contents are needed for an early rejection.
        for name in ["wrong.xlsm", "empty.xlsx", "large.xlsx"]:
            path = folder / name
            with path.open("xb") as f:
                if name == "large.xlsx":
                    f.truncate(128 * MIB + 1)
                elif name == "wrong.xlsm":
                    f.write(b"unsupported")
            s.select(path, "repair", "excel")
            no_output()
            require(p.is_disabled("#action"), name)
        results["extension_empty_limit"] = True
        broken = folder / "broken.xlsx"
        broken.write_bytes(b"PK\x03\x04")
        s.select(broken, "repair", "excel")
        p.click("#action")
        no_output()
        require(p.evaluate("lab.error") == "CORRUPT", "malformed ZIP was not rejected")
        results["malformed"] = True
        s.select(samples / "workbook8.xlsx", "optimize", "excel")
        p.click("#action")
        s.wait("scanning")
        p.wait_for_timeout(200)
        p.click("#cancel")
        no_output("cancelled")
        results["cancel_analysis"] = True
        s.select(samples / "workbook15.xlsx", "optimize", "excel")
        p.click("#action")
        s.wait("preview")
        p.click("#action")
        s.wait("writing")
        p.click("#cancel")
        no_output("cancelled")
        results["cancel_execution"] = True
        # Force the real paged writer to run out of storage after its first page.
        p.evaluate("lab.limit = 65536")
        s.select(samples / "workbook12.xls", "repair", "excel")
        p.click("#action")
        s.wait("preview")
        p.click("#action")
        no_output()
        require(p.evaluate("lab.error") == "CAPACITY", "expected storage limit")
        results["scratch_64k"] = True
        p.evaluate("delete lab.limit")
        changed = folder / "changed.xlsx"
        shutil.copyfile(samples / "workbook1.xlsx", changed)
        s.select(changed, "repair", "excel")
        p.click("#action")
        s.wait("preview")
        changed.write_bytes((samples / "workbook2.xlsx").read_bytes())
        p.click("#action")
        no_output()
        require(p.evaluate("lab.error") in ["READ", "INPUT_CHANGED"], "expected a stale source")
        results["changed_source"] = p.evaluate("lab.error")
        probe = folder / "grows.xlsx"
        tiny(probe)
        for codec in ["excel", "fast"]:
            dest = folder / (codec + ".xlsx")
            analysis, done, stats = s.run(probe, "optimize", codec, dest)
            require(analysis["optimize"]["actions"] and done["size_fallback"]
                    and not done["applied"]["actions"] and sha(probe) == sha(dest)
                    and stats["before_fallback"] > probe.stat().st_size, "invalid size fallback")
            results[codec + "_fallback"] = [probe.stat().st_size, stats["before_fallback"], dest.stat().st_size]
        # Same tab and a fresh worker each time. Reuse after cancellation and errors.
        for i in range(3):
            out = folder / f"repeat-{i}.xlsx"
            s.run(samples / "workbook1.xlsx", "repair", "excel", out)
            require(sha(out) == sha(BASE / "repaired/workbook1.xlsx"), "repeat changed bytes")
        results["repeats"] = 3
        s.check_network()
        results["offline_requests"] = 0
    finally:
        s.browser.close()
    hosted = Session(pw, "", online=True)
    try:
        out = folder / "hosted.xls"
        hosted.run(samples / "workbook12.xls", "repair", "excel", out)
        require(sha(out) == sha(BASE / "repaired/workbook12.xls"), "hosted result")
        hosted.check_network()
        results["mock_origin_requests_after_html"] = 0
    finally:
        hosted.browser.close()
    return results


if __name__ == "__main__":
    with sync_playwright() as pw, TemporaryDirectory(dir=ROOT / "target") as temp:
        print(json.dumps(controls(pw, Path(temp)), indent=2))
