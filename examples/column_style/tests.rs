use super::*;

fn fixture(left: usize, footer: &str) -> String {
    let right = letters(left + 3);
    let mut xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="B1:{right}10"/>
        <cols><col width="7" max="{}" min="{left}" style="0"/>
        <col hidden="1" style="0" min="{}" max="{}"/></cols><sheetData >"#,
        left + 1,
        left + 2,
        left + 3
    );
    for r in 1..=10 {
        xml += &format!(r#"<row spans="2:16384" r="{r}"><c r="B{r}" s="1"/>"#);
        if r <= 2 {
            xml += &format!(r#"<c r="D{r}"><v>5</v></c>"#);
        } else if r % 2 == 0 {
            xml += &format!(r#"<c r="G{r}" s="2"/>"#);
        }
        for x in left..left + 4 {
            xml += &format!(r#"<c r="{}{r}" s="1"/>"#, letters(x));
        }
        xml += "</row>";
    }
    xml + "</sheetData>" + footer + "</worksheet>"
}

fn probe(xml: &str) -> Result<Report> {
    scan(xml.as_bytes(), 3, &[], false)
}

fn repeated() -> String {
    let mut xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:D107"/>
        <cols><col min="1" max="4" style="0"/></cols><sheetData>"#
    );
    for n in 1..=107 {
        xml += &format!(
            r#"<row spans="1:4" r='{n}'><c s='1' r="A{n}"/><c r='B{n}' s='2'/><c r='D{n}' s='0'/></row>"#
        );
    }
    xml + "</sheetData></worksheet>"
}

#[test]
fn verified_batches_match_per_row_parsing_at_all_boundaries() -> Result<()> {
    let xml = repeated();
    let fast = probe(&xml)?;
    assert_eq!(
        (fast.start, fast.bottom, fast.candidates.len()),
        (2, 107, 2)
    );
    assert!(fast.candidates.iter().all(|c| c.savings.cells == 105));
    for replacement in [
        "",
        r#"<c r='B44' s='1'/>"#,
        r#"<c s='2' r='B44'/>"#,
        r#"<c r='B44' s='2'><v>1</v></c>"#,
        r#"<c r='B44' s='2' t='s'/>"#,
        r#"<c r='B44' s='2'><f>A1</f></c>"#,
    ] {
        let altered = xml.replace("<c r='B44' s='2'/>", replacement);
        let expected = scan(
            BufReader::with_capacity(7, altered.as_bytes()),
            3,
            &[],
            false,
        )?;
        for cap in [97, 251, 4096, 1 << 16] {
            assert_eq!(
                scan(
                    BufReader::with_capacity(cap, altered.as_bytes()),
                    3,
                    &[],
                    false
                )?,
                expected
            );
        }
    }
    for bad in ["B43", "A44", "XFE44"] {
        assert!(probe(&xml.replace("B44", bad)).is_err());
    }
    let changed = xml.replace("r='44'", "r='44' hidden='1'");
    assert_eq!(probe(&changed)?.start, 45);
    let guarded = xml.replace("</worksheet>", r#"<autoFilter ref="B1:D2"/></worksheet>"#);
    assert!(probe(&guarded)?.candidates.is_empty());
    Ok(())
}

#[test]
fn header_exclusion_requires_a_complete_header_and_no_eligible_styles() {
    let header_excludes = |data: &[u8]| {
        matches!(
            super::probe::header(data),
            Some(super::probe::Header::NoEligibleColumn)
        )
    };
    let head = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="B2:F20"/>
        <!-- <sheetData> --><cols><col min="1" max="2" style="1"/>"#
    );
    let missing = format!(
        "{head}<col min='3' max='6' width='13'/><col min='7' max='8' style='0'/></cols><sheetData>"
    );
    assert!(header_excludes(missing.as_bytes()));
    for n in 0..missing.len() {
        assert!(!header_excludes(&missing.as_bytes()[..n]), "prefix {n}");
    }
    for col in [
        "<col style='0' max='4' min='3'/>",
        "<col min='6' style = '2' max='16384'/>",
        "<col min='7' max='5'/>",
    ] {
        let xml = format!("{head}{col}</cols><sheetData >");
        assert!(!header_excludes(xml.as_bytes()));
    }
    let long = format!(
        "{head}{}<col min='3' max='5' style='1'/></cols><sheetData>",
        " ".repeat(20000)
    );
    assert!(!header_excludes(&long.as_bytes()[..16384]));
    assert!(!header_excludes(long.as_bytes()));
}

#[test]
fn missing_edge_checks_every_block_split_and_never_approves_a_candidate() -> Result<()> {
    use super::probe::{Header, Probe, header};
    for name in ["F", "AG", "XFD"] {
        let prefix = format!(
            r#"<worksheet xmlns="{NS}"><dimension ref="A1:{name}9"/>
            <cols><col min="1" max="16384" style="1"/></cols><sheetData>"#
        );
        for (data, absent) in [
            (format!(r#"<row r="9"><c r="{name}9" s="1"/></row>"#), false),
            (format!("<!-- {name} -->"), false),
            ("<row r='9'><c r='B9' s='1'/></row>".into(), true),
        ] {
            let xml = format!("{prefix}{data}</sheetData></worksheet>");
            for cap in 1..=32 {
                let Some(Header::CheckEdge(edge)) = header(prefix.as_bytes()) else {
                    panic!("missing edge check")
                };
                let mut p = Probe::new(xml.as_bytes(), xml.len() as u64);
                p.missing_edge = Some(edge);
                let mut buf = vec![0; cap];
                while p.read(&mut buf)? != 0 {}
                assert!(p.complete());
                assert_eq!(p.missing_edge.is_some(), absent, "{name} {cap}");
            }
        }
    }
    Ok(())
}

#[test]
fn unstyled_sheet_needs_neither_xfs_nor_a_second_pass_for_tail() -> Result<()> {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let name = "xl/worksheets/sheet1.xml";
    let xml = repeated()
        .replace(" style=\"0\"", "")
        .replace("<sheetData>", &format!("<sheetData>{}", " ".repeat(40000)));
    assert!(probe(&xml)?.candidates.is_empty());
    let mut zip = ZipWriter::new(tempfile::tempfile()?);
    zip.start_file(name, SimpleFileOptions::default())?;
    zip.write_all(xml.as_bytes())?;
    let mut archive = ZipArchive::new(zip.finish()?)?;
    let xfs = Xfs::new();
    let mut output = Vec::new();
    let mut collect = |src: &mut (dyn Read + Send), size| {
        assert_eq!(std::io::copy(src, &mut output)?, size);
        Ok(())
    };
    assert_eq!(
        inspect(&mut archive, name, &xfs, Some(&mut collect), false)?,
        None
    );
    assert_eq!(output, xml.as_bytes());
    assert!(xfs.get().is_none());
    assert!(inspect(&mut archive, name, &xfs, None, true).is_err());
    assert!(xfs.get().is_some_and(Result::is_err));
    Ok(())
}

#[test]
fn suffix_only_rejects_with_unambiguous_terminal_evidence() -> Result<()> {
    let excluded = |raw: &[u8]| -> Result<bool> {
        let mut p = super::probe::Probe::new(raw, raw.len() as u64);
        let mut tiny = [0; 7];
        while p.read(&mut tiny)? != 0 {
            assert!(!p.rules_out());
        }
        Ok(p.rules_out())
    };
    let end = b"<row r='9'><c r='A9'><v>1</v></c></row></sheetData></worksheet>";
    assert!(excluded(end)?);
    let paired = "<row r='1'><c r='A1'><v>1</v></c></row>";
    let anchor = "<row r='9'><c r='A9' s='1'/></row></sheetData>";
    assert!(excluded(format!("{paired}{anchor}").as_bytes())?);
    assert!(!excluded(
        format!("{paired}<row r='2'><c r='A2' s='1'/><c r='B2' s='1'/></row>{anchor}").as_bytes()
    )?);
    assert!(!excluded(repeated().as_bytes())?);
    assert!(!excluded(fixture(26, "").as_bytes())?);
    for (start, close) in [("<!--", "-->"), ("<?x ", "?>"), ("<![CDATA[", "]]>")] {
        let fake = format!("{start}</c></row></sheetData>{close}");
        assert!(!excluded(fake.as_bytes())?);
    }
    let mut truncated = super::probe::Probe::new(&end[..], end.len() as u64 + 1);
    std::io::copy(&mut truncated, &mut std::io::sink())?;
    assert!(!truncated.rules_out());
    let mut surplus = super::probe::Probe::new(&end[..], end.len() as u64 - 1);
    assert!(std::io::copy(&mut surplus, &mut std::io::sink()).is_err());
    Ok(())
}

#[test]
fn inconclusive_probe_reopens_for_validation_without_rerunning_tail() -> Result<()> {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let name = "xl/worksheets/different.xml";
    let xml = repeated().replace(
        "<sheetData>",
        &format!("<sheetData>{}", " ".repeat((1 << 20) + 7)),
    );
    assert!(!prefer_full_scan(&xml.as_bytes()[..1 << 20]));
    let mut zip = ZipWriter::new(tempfile::tempfile()?);
    zip.start_file(name, SimpleFileOptions::default())?;
    zip.write_all(xml.as_bytes())?;
    let mut archive = ZipArchive::new(zip.finish()?)?;
    let mut calls = 0;
    let mut consume = |src: &mut (dyn Read + Send), size| {
        calls += 1;
        assert_eq!(std::io::copy(src, &mut std::io::sink())?, size);
        Ok(())
    };
    let expected = probe(&xml)?;
    assert_eq!(
        inspect(
            &mut archive,
            name,
            &Xfs::from(Ok(3)),
            Some(&mut consume),
            false
        )?,
        Some(expected)
    );
    assert_eq!(calls, 1);
    assert!(inspect(&mut archive, name, &Xfs::from(Ok(1)), None, false).is_err());
    Ok(())
}

#[test]
fn shared_reader_preserves_original_bytes_and_propagates_failures() -> Result<()> {
    let xml = repeated();
    let bytes = xml.as_bytes();
    let size = bytes.len() as u64;
    let mut copy = vec![];
    let mut consume = |r: &mut (dyn Read + Send), _| {
        let mut block = [0; 257];
        loop {
            let n = r.read(&mut block)?;
            if n == 0 {
                break;
            }
            copy.extend_from_slice(&block[..n]);
            block.fill(0);
        }
        Ok(())
    };
    let checked = shared::paired(bytes, size, &mut consume, |r| scan(r, 3, &[], false))?;
    assert_eq!(copy, bytes);
    assert_eq!(checked, probe(&xml)?);
    assert!(shared::paired(bytes, size, &mut |_, _| Ok(()), |_| Ok(())).is_err());
    assert!(
        shared::paired(bytes, size, &mut |_, _| bail!("tail failed"), |r| scan(
            r,
            3,
            &[],
            false
        ))
        .is_err()
    );
    assert!(shared::paired(bytes, size, &mut drain, |r| scan(r, 1, &[], false)).is_err());
    Ok(())
}

#[test]
fn layout_and_spelling_do_not_define_the_rectangle() -> Result<()> {
    for x in [26, 703, MAX_COL - 3] {
        let xml = fixture(x, "");
        let r = probe(&xml)?;
        assert_eq!((r.start, r.bottom), (3, 10));
        assert_eq!(r.candidates.len(), 4);
        for (i, c) in r.candidates.iter().enumerate() {
            assert_eq!((c.col, c.old, c.target, c.savings.cells), (x + i, 0, 1, 7));
            assert_eq!(
                c.savings.bytes,
                7 * format!(r#"<c r="{}3" s="1"/>"#, letters(x + i)).len() as u64
            );
        }
        let tag = letters(x);
        let changed = xml.replace(
            &format!(r#"r="{tag}5" s="1""#),
            &format!(r#"s="1" r="{tag}5""#),
        );
        assert_ne!(changed, xml);
        assert_eq!(probe(&changed)?.candidates, r.candidates);
    }
    Ok(())
}

#[test]
fn independent_styles_on_both_sides_of_a_gap() -> Result<()> {
    let mut xml = fixture(26, "")
        .replace(r#"<c r="AA2" s="1"/>"#, "")
        .replace(r#"<c r="AC1" s="1"/>"#, r#"<c r="AC1"><f>1</f></c>"#);
    for r in 1..=10 {
        xml = xml.replace(
            &format!(r#"r="AB{r}" s="1""#),
            &format!(r#"s="2" r="AB{r}""#),
        );
    }
    let r = probe(&xml)?;
    let groups: Vec<_> = r
        .candidates
        .iter()
        .map(|c| (c.col, c.target, c.savings.cells))
        .collect();
    assert_eq!(groups, [(26, 1, 7), (28, 2, 7)]);
    Ok(())
}

#[test]
fn local_conflicts_and_late_protection_are_column_local() -> Result<()> {
    let xml = fixture(
        26,
        r#"<autoFilter ref="B1:Z1"/><mergeCells><mergeCell ref="AB1:AB2"/></mergeCells>"#,
    );
    for replacement in [
        "",
        r#"<c r="AC1" s="2"/>"#,
        r#"<c r="AC1" s="1" t="s"/>"#,
        r#"<c r="AC1" s="1"><f>1</f></c>"#,
        r#"<c r="AC1" s="1"><v>0</v></c>"#,
    ] {
        let changed = xml.replace(r#"<c r="AC1" s="1"/>"#, replacement);
        let r = probe(&changed)?;
        assert_eq!(r.candidates.len(), 1);
        assert_eq!(r.candidates[0].col, 27);
        assert_eq!(r.start, 3);
    }
    let xml = fixture(
        26,
        r#"<dataValidations><dataValidation sqref="AA2 AB5:AC6"/></dataValidations>"#,
    );
    assert!(
        scan(xml.as_bytes(), 3, &["Z99".into()], false)?
            .candidates
            .is_empty()
    );
    Ok(())
}

#[test]
fn reuse_works_across_gaps_but_promotion_needs_full_coverage() -> Result<()> {
    let xml = fixture(26, "");
    let xml = xml
        .replace(
            r#"max="27" min="26" style="0""#,
            r#"max="27" min="26" style="1""#,
        )
        .replace(r#"<c r="Z4" s="1"/>"#, "")
        .replace(r#"<c r="AA5" s="1"/>"#, r#"<c r="AA5" s="2"/>"#)
        .replace(r#"<c r="AB1" s="1"/>"#, "");
    let r = probe(&xml)?;
    let result: Vec<_> = r
        .candidates
        .iter()
        .map(|c| (c.col, c.old, c.target, c.savings.cells))
        .collect();
    assert_eq!(result, [(26, 1, 1, 6), (27, 1, 1, 6), (29, 0, 1, 7)]);
    let a = xml.find("<row ").unwrap();
    let b = xml.find("</row>").unwrap() + 6;
    let gap = xml.replace(&xml[a..b], "").replace("B1:AC10", "B2:AC10");
    assert!(probe(&gap)?.candidates.iter().all(|c| c.old == c.target));
    Ok(())
}

#[test]
fn reject_ambiguous_input_and_reset_after_special_rows() -> Result<()> {
    let xml = fixture(26, "");
    for (a, b) in [
        ("AC10\"/>", "AD10\"/>"),
        ("AC8", "AC7"),
        ("AC8", "AB8"),
        ("AC8", "XFE8"),
        ("AC8", "AC1048577"),
        ("min=\"28\"", "min=\"27\""),
        ("s=\"1\"", "s=\"3\""),
        ("</worksheet>", "<extLst/></worksheet>"),
        ("r=\"8\"", "r=\"9\""),
    ] {
        let changed = xml.replace(a, b);
        assert_ne!(changed, xml);
        assert!(probe(&changed).is_err(), "{a} {b}");
    }
    let r = probe(&xml.replace("r=\"7\"", "r=\"7\" customFormat=\"1\""))?;
    assert_eq!(r.start, 8);
    assert_eq!(r.candidates[0].savings.cells, 2);
    assert!(
        probe(&xml.replace("r=\"9\"", "r=\"9\" ht=\"30\""))?
            .candidates
            .is_empty()
    );
    Ok(())
}

#[test]
fn xf_identity_is_workbook_local() -> Result<()> {
    let xml = format!(
        r#"<styleSheet xmlns="{NS}"><cellXfs count="2"><xf fontId="2" xfId="7"/><xf xfId="7" fontId="2"/></cellXfs></styleSheet>"#
    );
    assert_eq!(styles(xml.as_bytes())?, 2);
    assert!(styles(xml.replace("count=\"2\"", "count=\"3\"").as_bytes()).is_err());
    Ok(())
}

#[test]
fn sparse_right_boundary_survives_when_absent_from_both_end_rows() -> Result<()> {
    let xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="B1:Z5"/>
        <cols><col min="26" max="26" style="1"/></cols><sheetData>
        <row r="1"><c r="B1" s="1"/></row>
        <row r="2"><c r="B2" s="1"/><c r="Z2" s="1"/></row>
        <row r="3"><c r="B3" s="1"/><c r="Z3" s="1"/></row>
        <row r="4"><c r="B4" s="1"/><c r="Z4" s="1"/></row>
        <row r="5"><c r="B5" s="1"/></row>
        </sheetData></worksheet>"#
    );
    let report = probe(&xml)?;
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(report.candidates[0].savings.cells, 2);
    Ok(())
}

#[test]
fn exhaustive_small_columns_match_a_materialized_grid() -> Result<()> {
    // The middle column has five possible states in each of six rows:
    // missing, business value, empty with XF 0, 1 or 2. Its default is 0.
    // In row 4 the middle cell, if present, must be retained as the first cell.
    for mut code in 0..5usize.pow(6) {
        let states: [usize; 6] = std::array::from_fn(|_| {
            let v = code % 5;
            code /= 5;
            v
        });
        let mut sheet = Sheet::new((1, 1), (3, 6));
        sheet.define(2, MAX_COL, Some(0))?;
        sheet.protect(3, MAX_COL);
        for (i, &state) in states.iter().enumerate() {
            let mut cells = vec![];
            if i != 3 {
                cells.push(Cell {
                    col: 1,
                    blank: Some(0),
                    bytes: 10,
                });
            }
            if state > 0 {
                cells.push(Cell {
                    col: 2,
                    blank: state.checked_sub(2),
                    bytes: 20 + i as u64,
                });
            }
            cells.push(Cell {
                col: 3,
                blank: Some(0),
                bytes: 11,
            });
            sheet.row(i + 1, true, &cells)?;
        }

        // Direct definition, independent of epochs and streaming counters.
        let target = if states.iter().all(|&v| v == states[0]) && states[0] >= 2 {
            states[0] - 2
        } else {
            0
        };
        let positions: Vec<_> = (1..5)
            .filter(|&i| {
                i != 3
                    && states[..i].iter().any(|&v| v != 0)
                    && states[i] == target + 2
                    && !states[i..].contains(&1)
            })
            .collect();
        let got = sheet.finish()?;
        if positions.is_empty() {
            assert!(got.is_empty(), "{states:?}");
        } else {
            assert_eq!(
                got,
                [Candidate {
                    col: 2,
                    old: 0,
                    target,
                    savings: model::Savings {
                        cells: positions.len() as u64,
                        bytes: positions.iter().map(|&i| 20 + i as u64).sum(),
                    },
                }],
                "{states:?}"
            );
        }
    }
    Ok(())
}
