"""Private sample data is not required for these checks."""
import re
import unittest
import xml.etree.ElementTree as ET

import inventory
import probes
import rows
import summarize


class ProbeTests(unittest.TestCase):
    xml = (b'<worksheet><dimension ref="A1:E1"/><sheetData><row r="1">'
           b'<c r="A1" s="0"/><c r="B1" t="s"><v>1</v></c>'
           b'<c r="C1"><f t="shared" ref="C1:D1" si="0">A1+1</f><v>7</v></c>'
           b'<c r="D1"><f t="shared" si="0"/><v>9</v></c>'
           b'<c r="E1" t="e"><f>VLOOKUP(A1,[3]S!$B:$C,2,0)</f><v>#N/A</v></c>'
           b'</row></sheetData><autoFilter ref="A1:E1"/></worksheet>')
    external = (b'<externalBook><sheetNames><sheetName val="X"/><sheetName val="Y"/>'
                b'<sheetName val="Z"/><sheetName val="A"/></sheetNames>'
                b'<sheetDataSet><sheetData sheetId="0"/><sheetData sheetId="1" refreshError="1"/>'
                b'<sheetData sheetId="2" refreshError="1"><row r="2"><cell r="B2">'
                b'<v>5</v></cell></row></sheetData><sheetData sheetId="3"/></sheetDataSet></externalBook>')

    def test_counts_and_formula_contrasts(self):
        s = inventory.sheet_counts(13, 10, self.xml)
        self.assertEqual((s["cells"], s["empty_cells"], s["v"], s["formulas"],
                          s["shared"], s["lookup3"]), (5, 1, 4, 3, 2, 1))
        self.assertEqual(s["shared_bodies"], 1)
        self.assertEqual(s["array_bytes"], 0)
        cache = probes.worksheet(self.xml, 10, "CACHE")
        self.assertNotIn(b"<f", cache)
        self.assertEqual(re.findall(b"<v>(.*?)</v>", cache), [b"1", b"7", b"9", b"#N/A"])
        self.assertEqual(probes.worksheet(self.xml, 10, "NO10_15"), cache)
        self.assertEqual(probes.worksheet(self.xml, 12, "NO10_15"), self.xml)
        no3 = probes.worksheet(self.xml, 10, "NO3")
        self.assertIn(b'<f t="shared" si="0"/>', no3)
        self.assertIn(b'<c r="E1" t="e"><v>#N/A</v></c>', no3)

    def test_formula_locations(self):
        cells = [self.xml.replace(b'r="E1"', b'r="E%d"' % i) for i in (1, 2, 4)]
        self.assertEqual(inventory.locations(13, 10, b"".join(cells)), [
            dict(sample=13, sheet=10, family="lookup3", column="E", first=1, last=4, runs=2, count=3)])
        self.assertEqual(inventory.locations(11, 37, self.xml), [])
        self.assertEqual(inventory.locations(11, 37, self.xml.replace(b"VLOOKUP", b"XLOOKUP"))[0]["count"], 1)
        self.assertEqual(inventory.locations(11, 12, self.xml.replace(b"shared", b"array"))[0]["column"], "C")

    def test_rows(self):
        self.assertEqual(probes.worksheet(self.xml, 1, "BLANKS"),
                         self.xml.replace(b'<c r="A1" s="0"/>', b""))
        self.assertEqual(probes.worksheet(self.xml, 1, "EMPTY"),
                         b'<worksheet><dimension ref="A1:E1"/><sheetData/><autoFilter ref="A1:E1"/></worksheet>')

    def test_lookup(self):
        local = probes.lookup_contrast(self.xml, "LOCAL3", b"'X'!")
        self.assertEqual(len(local), len(self.xml))
        self.assertIn(b"VLOOKUP(A1, 'X'!$B:$C", local)
        bounded = probes.lookup_contrast(self.xml, "BOUND3", None)
        self.assertIn(b"[3]S!$B$1:$C$338", bounded)
        for g, expected in (("KEY3", b"A1"), ("CONST3", b"0")):
            probe = probes.lookup_contrast(self.xml, g, None)
            self.assertEqual(len(probe), len(self.xml))
            self.assertEqual(list(inventory.FORMULA.finditer(probe))[-1][1].strip(), expected)
            self.assertEqual(inventory.FORMULA.sub(b"", probe), inventory.FORMULA.sub(b"", self.xml))

    def test_links(self):
        slim = probes.slim(self.external, {b"A"})
        self.assertNotIn(b'val="Y"', slim)
        self.assertIn(b'val="A"', slim)
        self.assertIn(b'<sheetData sheetId="1" refreshError="1"><row', slim)
        self.assertEqual(probes.slim(self.external, {b"missing"}), self.external)
        rows = probes.patch("xl/externalLinks/externalLink1.xml", self.external, "LINKROWS", {})
        self.assertNotIn(b"<cell ", rows)
        self.assertEqual(len(ET.fromstring(rows).find("sheetDataSet")), 4)
        ET.fromstring(slim)

    def test_protect_reserved(self):
        heading = b'<definedName name="_xlnm.Print_Area">#REF!</definedName>'
        wb = heading + b'<definedName name="Text">"A"</definedName><definedName name="B">#REF!</definedName>'
        for k in ("BROKEN", "ARRAY", "TEXT"):
            self.assertIn(heading, probes.patch(inventory.BOOK, wb, k, {}))
        self.assertEqual(probes.patch(inventory.BOOK, wb, "ARRAY", {}), wb)
        self.assertNotIn(b'name="B"', probes.patch(inventory.BOOK, wb, "BROKEN", {}))

    def test_remove_links_after_emptying(self):
        ext = b'<externalReferences><externalReference id="4"/></externalReferences>'
        built = b'<definedName name="_xlnm.Print_Area">T!A1</definedName>'
        wb = (b'<workbook>' + ext + b'<definedNames>' + built
              + b'<definedName name="_xlnm.Database">[1]T!A1</definedName>'
              + b'<definedName name="unused">[1]S!A1</definedName></definedNames></workbook>')
        meta = probes.patch(inventory.BOOK, wb, "META", {})
        shell = probes.patch(inventory.BOOK, wb, "SHELL", {})
        self.assertIn(built, meta)
        self.assertNotIn(b"[1]", meta)
        self.assertEqual(meta.replace(ext, b""), shell)
        self.assertNotIn(b"<row", probes.patch("xl/worksheets/sheet1.xml", self.xml, "META", {}))

    def test_plain_blank_rows(self):
        dim = b'<dimension ref="A2:D500"/>'
        a = b'<row r="25" spans="1:4"><c r="A25"/><c r="D25"/></row>'
        keep = (b'<row r="26" spans="1:4" hidden="1"><c r="A26"/></row>'
                b'<row r="27" spans="1:4"><c r="A27" s="100"/></row>'
                b'<row r="28" spans="1:4"><c r="A28"><v>1</v></c></row>'
                b'<row r="500" spans="1:4"><c r="A500"/></row>')
        self.assertEqual(probes.worksheet(dim+a+keep, 25, "ROWS20"), dim+keep)
        self.assertEqual(probes.worksheet(dim+a+keep, 19, "ROWS20"), dim+a+keep)
        self.assertEqual(probes.worksheet(dim+a+keep, 20, "CELLS20"),
                         dim + b'<row r="25" spans="1:4"></row>' + keep)

    def test_column_segments(self):
        one = b'<col min="1" max="16384" width="9" style="3"/>'
        two = b'<col min="1" max="5" width="9" style="3"/><col min="6" max="16384" width="9" style="3"/>'
        self.assertEqual(rows.expand_columns(one), rows.expand_columns(two))
        self.assertNotEqual(rows.expand_columns(one), rows.expand_columns(two.replace(b'style="3"', b'style="4"')))
        with self.assertRaises(AssertionError):
            rows.expand_columns(two.replace(b'min="6"', b'min="4"'))

    def test_sheet_partition(self):
        parts = [probes.DROP[g] for g in ("EMPTY12", "EMPTY37", "EMPTY9_10", "EMPTY20", "OTHER34")]
        self.assertEqual(sum(map(len, parts)), 48)
        self.assertEqual(set.union(*parts), set(range(1, 49)))
        self.assertEqual(probes.DROP["ONLYPAIR"], set.union(*parts[2:]))
        self.assertEqual(probes.worksheet(self.xml, 12, "ONLYPAIR"), self.xml)
        rest = [probes.DROP[g] for g in ("FIRST8", "MID8", "NEXT7", "LAST11")]
        self.assertEqual(sum(map(len, rest)), 34)
        self.assertEqual(set.union(*rest), probes.OTHER)
        self.assertEqual(probes.worksheet(self.xml, 37, "NOOTHER"), self.xml)
        self.assertEqual(probes.worksheet(self.xml, 5, "REST34"), probes.worksheet(self.xml, 5, "EMPTY"))
        self.assertEqual(probes.worksheet(self.xml, 5, "NOOTHER"), probes.worksheet(self.xml, 5, "CACHE"))

    def test_small_sheets(self):
        all_cells = probes.worksheet(self.xml, 4, "CACHE")
        for label in ("ONLY34", "META34", "SHELL34"):
            self.assertEqual(probes.sparse_sheet(self.xml, 4, label), all_cells)
            self.assertEqual(probes.sparse_sheet(self.xml, 12, label), probes.worksheet(self.xml, 12, "EMPTY"))
        for label, count, values in (("ROW34", 0, 0), ("BLANK34", 1, 0), ("ONE34", 1, 1),
                                     ("ROWS34", 0, 0), ("PLAIN34", 5, 4)):
            out = probes.sparse_sheet(self.xml, 4, label)
            self.assertEqual(out.count(b"<c "), count)
            self.assertEqual(out.count(b"<v>"), values)
            self.assertNotIn(b' s="0"', out)
            ET.fromstring(out)

    def test_style_probes(self):
        self.assertEqual(probes.patch("xl/worksheets/sheet12.xml", self.xml, "PLAINSMALL", {}), self.xml)
        self.assertEqual(probes.patch("xl/worksheets/sheet12.xml", self.xml, "PLAIN12", {}),
                         self.xml.replace(b' s="0"', b''))
        simple = b'<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>'
        rich = (b'<xf numFmtId="3" fontId="7" fillId="1" borderId="2" xfId="22">'
                b'<alignment vertical="center" wrapText="1" shrinkToFit="1"/></xf>')
        styles = (b'<styleSheet><cellXfs count="1995">' + simple + rich*1996 + b'</cellXfs></styleSheet>')
        self.assertEqual(probes.styles11(styles, "COUNT11"), styles.replace(b'1995', b'1997'))
        self.assertEqual(probes.styles11(styles, "SAME11"), styles.replace(rich, simple))
        self.assertNotIn(b'wrapText="1"', probes.styles11(styles, "WRAP11"))
        self.assertIn(b'vertical="center"', probes.styles11(styles, "WRAP11"))
        self.assertNotIn(b'<alignment', probes.styles11(styles, "ALIGN11"))
        self.assertEqual(probes.styles11(styles, "FONT11"), styles.replace(b'fontId="7"', b'fontId="0"'))
        self.assertEqual(probes.styles11(styles, "NOWRAP"), styles.replace(b'wrapText="1"', b'wrapText="0"'))
        self.assertEqual(probes.styles11(styles, "NOSHRINK"), styles.replace(b'shrinkToFit="1"', b'shrinkToFit="0"'))
        self.assertEqual(probes.styles11(styles, "XF32", {1}), styles.replace(b'wrapText="1"', b'wrapText="0"', 1))

    def test_row_height(self):
        xml = (b'<sheetFormatPr defaultRowHeight="15"/><row r="1"/><row r="2"><c r="A2" s="1"/></row>'
               b'<row r="3" ht="33"><c r="A3" s="1"/></row><row r="4" ht="25"><c r="A4" s="2"/></row>')
        self.assertEqual(probes.fixed_height(xml, 1, "PIN32", {1}), xml)
        self.assertEqual(probes.fixed_height(xml, 32, "PINREST", {1}), xml)
        self.assertEqual(probes.fixed_height(xml, 32, "ADDHT34", {1}), xml.replace(b'r="2"', b'r="2" ht="15"'))
        fixed = xml.replace(b'ht="33"', b'ht="33" customHeight="1"')
        self.assertEqual(probes.fixed_height(xml, 32, "STORED34", {1}), fixed)
        self.assertEqual(probes.fixed_height(xml, 32, "PIN34", {1}),
                         fixed.replace(b'r="2"', b'r="2" ht="15" customHeight="1"'))

    def test_invalid_runs(self):
        base = dict(sample="15", group="MANUAL", batch="test", sheets="12", mode="-4135",
                    read_only="True", saved="True", state="2", other_excel="0", private_mib="300",
                    cpu_ms="4000", dirty_ms="50", dirty_state="0", full_ms="", full_state="")
        runs = [dict(base, round=str(r), open_ms=str(ms)) for r, ms in enumerate([1040, 3000, 1050], 1)]
        self.assertEqual(summarize.summarize(runs)[0]["median_ms"], 1050)
        summarize.summarize(runs[:2]+[dict(runs[2], other_excel="1", other_cpu_ms="15.625")])
        for invalid in (runs[1:], runs + [runs[0]], runs[:2]+[dict(runs[2], other_excel="1")],
                        runs[:2]+[dict(runs[2], other_excel="1", other_cpu_ms="60")],
                        runs[:2]+[dict(runs[2], mode="-4105")]):
            with self.assertRaises(ValueError):
                summarize.summarize(invalid)

    def test_cpu_intervals(self):
        points = [(0, 0), (33, 16), (66, 16), (99, 16), (130, 31)]
        self.assertEqual(summarize.cpu_metrics(points)["longest_flat_ms"], 66)
        with self.assertRaises(ValueError):
            summarize.cpu_metrics(points + [(140, 15)])

    def test_paired_differences(self):
        trials = [dict(batch="modes", sample="11", group=g, round=i, open_ms=ms)
                  for g, series in (("AUTO", [100, 115, 108]), ("MANUAL", [94, 114, 103]))
                  for i, ms in enumerate(series, 1)]
        pair = summarize.paired(trials)[0]
        self.assertEqual((pair["faster"], pair["paired_median_ms"], pair["min_ms"]), (3, 5, 1))
        with self.assertRaises(ValueError):
            summarize.paired(trials[:-1])


if __name__ == "__main__":
    unittest.main()
