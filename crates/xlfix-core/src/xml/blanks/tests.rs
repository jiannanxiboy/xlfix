use super::*;

pub(super) fn layout_for(xml: &str) -> Result<Layout> {
    Layout::discover(
        Input::new(xml.as_bytes(), xml.len() as u64, "test", &|_| {}, "scan"),
        4,
        &[],
        None,
        2,
    )
}

fn rewrite(xml: &str, layout: &Layout) -> Result<(String, Summary)> {
    let mut dst = vec![];
    let summary = layout.rewrite(
        Input::new(xml.as_bytes(), xml.len() as u64, "test", &|_| {}, "write"),
        |v| Ok(dst.write_all(v)?),
    )?;
    assert_eq!(summary.saved, xml.len() as i64 - dst.len() as i64);
    Document::parse(from_utf8(&dst)?)?;
    Ok((String::from_utf8(dst)?, summary))
}

fn probe(xml: &str) -> Result<(String, Summary)> {
    rewrite(xml, &layout_for(xml)?)
}

pub(super) fn wide() -> String {
    let mut xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:H5"/><cols><col min="1" max="10" width="13" style="3"/></cols><sheetData>"#
    );
    for r in 1..=5 {
        xml += &format!(
            r#"<row spans="1:8" r="{r}"><c r="A{r}" s="2"><v>1</v></c><c r="B{r}" s="1"/>"#
        );
        for c in 3..=8 {
            xml += &format!(r#"<c r="{}{r}" s="1"/>"#, letters(c));
        }
        xml += "</row>";
    }
    xml + r#"</sheetData><autoFilter ref="A1:B4"/></worksheet>"#
}

fn tall() -> String {
    let mut xml = format!(r#"<worksheet xmlns="{NS}"><dimension ref="B1:D10"/><sheetData>"#);
    for r in 1..=10 {
        xml += &format!(r#"<row r="{r}" spans="2:4">"#);
        for col in ["B", "C"] {
            if r <= 3 {
                xml += &format!(r#"<c r="{col}{r}" s="2"><v>7</v></c>"#);
            } else {
                xml += &format!(r#"<c r="{col}{r}" s="1"/>"#);
            }
        }
        if r == 4 {
            xml += r#"<c r="D4" s="0"><f>1+1</f><v>2</v></c>"#;
        }
        xml += "</row>";
    }
    xml + r#"</sheetData><autoFilter ref="B1:D3"/></worksheet>"#
}

#[test]
fn malformed_or_opaque_inputs_fail_closed() {
    for (a, b) in [
        ("B5", "C5"),
        ("B5", "B6"),
        ("B5", "XFE5"),
        ("s=\"1\"", "s=\"5\""),
        ("B1:D10", "B1:D11"),
        ("</worksheet>", "<extLst/></worksheet>"),
        ("</worksheet>", "<legacyDrawing/></worksheet>"),
        ("</sheetData>", "<row r=\"11\"/></sheetData>"),
        ("<sheetData>", "<sheetData xmlns=\"foreign\">"),
    ] {
        let xml = tall().replace(a, b);
        assert_ne!(xml, tall());
        assert!(probe(&xml).is_err(), "{a}");
    }
}

fn actual(xml: &str) -> Result<(String, Summary)> {
    let layout = Layout::discover(
        Input::new(xml.as_bytes(), xml.len() as u64, "test", &|_| {}, "scan"),
        4,
        &[],
        None,
        MIN_DISCARD_RUN,
    )?;
    rewrite(xml, &layout)
}

fn horizontal(end: usize, gap: usize) -> String {
    let mut xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:{}1"/><sheetData><row r="1" ht="18" customHeight="1"><c r="A1" s="2"><v>9</v></c>"#,
        letters(end)
    );
    for c in 2..=end {
        if gap != c {
            xml += &format!(r#"<c r="{}1" s="1"/>"#, letters(c));
        }
    }
    xml + "</row></sheetData></worksheet>"
}

#[test]
fn a_single_inherited_cell_is_sufficient_for_discovery() -> Result<()> {
    let xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:D4"/><cols><col min="2" max="2" width="13" style="3"/></cols><sheetData><row r="1"><c r="A1"><v>8</v></c></row><row r="2"><c r="B2" s="3"/></row><row r="4"><c r="D4" s="1"/></row></sheetData></worksheet>"#
    );
    let layout = Layout::discover(
        Input::new(xml.as_bytes(), xml.len() as u64, "test", &|_| {}, "scan"),
        4,
        &[],
        None,
        MIN_DISCARD_RUN,
    )?;
    assert!(layout.candidate());
    let (out, m) = rewrite(&xml, &layout)?;
    assert_eq!(
        out,
        xml.replace(r#"<row r="2"><c r="B2" s="3"/></row>"#, "")
    );
    assert_eq!(
        (m.count(), m.lossless, m.inherited, m.cols, m.rows),
        (1, 1, 1, 0, 0)
    );
    assert!(!m.effect().contains("10,000"));
    assert_eq!(actual(&out)?.0, out);
    Ok(())
}

#[test]
fn short_matches_respect_row_precedence_and_keep_exceptions() -> Result<()> {
    let xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:F6"/><cols><col min="3" max="3" width="15" style="3"/></cols><sheetData><row r="1"><c r="A1" s="2"><v>5</v></c></row><row r="2" s="1" customFormat="1"><c r="B2" s="1"/><c r="C2" s="1"/><c r="D2" s="1"/></row><row r="3"><c r="B3" s="0"/><c r="C3" s="3"/></row><row r="4" s="0" customFormat="1"><c r="C4" s="0"/></row><row r="5" s="2" customFormat="1"><c r="C5" s="3"/><c r="D5" s="2"/></row><row r="6"><c r="F6" s="2"/></row></sheetData></worksheet>"#
    );
    let (out, m) = actual(&xml)?;
    assert_eq!(
        (m.count(), m.lossless, m.inherited, m.cols, m.rows),
        (7, 7, 7, 0, 0)
    );
    assert!(out.contains(r#"<row r="4" s="0" customFormat="1"></row>"#));
    assert!(out.contains(r#"<row r="5" s="2" customFormat="1"><c r="C5" s="3"/></row>"#));
    assert!(out.contains(r#"<c r="F6" s="2"/>"#));
    assert!(!out.contains(r#"<row r="3""#));
    assert_eq!(actual(&out)?.0, out);
    Ok(())
}

#[test]
fn inherited_cleanup_respects_content_metadata_and_protected_ranges() -> Result<()> {
    let xml = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:G3"/><sheetData><row r="1"><c r="A1" s="0"/><c r="B1" s="0"/><c r="C1" s="0" t="n"/></row><row r="2"><c r="C2"><f>1</f></c><c r="D2" s="0"/><c r="E2" s="0"/><c r="F2" s="0"/></row><row r="3"><c r="G3" s="0"/></row></sheetData><mergeCells><mergeCell ref="D2:E2"/></mergeCells></worksheet>"#
    );
    let (out, m) = actual(&xml)?;
    assert_eq!(out, xml.replace(r#"<c r="F2" s="0"/>"#, ""));
    assert_eq!((m.lossless, m.inherited), (1, 1));
    Ok(())
}

#[test]
fn inherited_and_discarded_counts_are_disjoint() -> Result<()> {
    for n in [10_000, 10_001] {
        let xml = horizontal(n + 1, 0).replace(
            "<sheetData>",
            r#"<cols><col min="2" max="2" width="11" style="1"/></cols><sheetData>"#,
        );
        let (out, m) = actual(&xml)?;
        assert_eq!((m.inherited, m.lossless), (1, 1));
        assert_eq!(m.count() - m.lossless, if n == 10_000 { 0 } else { 9_999 });
        assert_eq!(actual(&out)?.0, out);
    }
    Ok(())
}

#[test]
fn a_promoted_row_must_not_drop_a_match_to_its_old_default() -> Result<()> {
    let xml = horizontal(MAX_COL, 0)
        .replace(r#"ht="18""#, r#"s="2" customFormat="1" ht="18""#)
        .replace(r#"r="E1" s="1""#, r#"r="E1" s="2""#);
    let (out, m) = actual(&xml)?;
    assert_eq!((m.rows, m.inherited, m.lossless), (1, 0, MAX_COL - 3));
    assert!(out.contains(r#"<c r="E1" s="2"/><c r="XFD1" s="1"/>"#));
    assert_eq!(actual(&out)?.0, out);
    Ok(())
}

#[test]
fn exact_limit_is_not_enough_on_either_axis() -> Result<()> {
    for n in [10_000, 10_001] {
        let xml = horizontal(n + 1, 0);
        let (out, m) = actual(&xml)?;
        assert_eq!(m.horizontal, if n == 10_000 { 0 } else { 10_000 });
        assert_eq!(m.rows, 0);
        assert!(!out.contains("customFormat"));
        let mut xml = format!(
            r#"<worksheet xmlns="{NS}"><dimension ref="A1:A{}"/><sheetData><row r="1"><c r="A1"><v>1</v></c></row>"#,
            n + 1
        );
        for r in 2..=n + 1 {
            xml += &format!(r#"<row r="{r}"><c r="A{r}" s="2"/></row>"#);
        }
        xml += "</sheetData></worksheet>";
        let (out, m) = actual(&xml)?;
        assert_eq!(m.vertical, if n == 10_000 { 0 } else { 10_000 });
        assert_eq!(m.cols, 0);
        assert!(!out.contains("<cols>"));
    }
    for xml in [
        horizontal(12000, 6000),
        horizontal(12000, 0)
            .replace(r#"r="ZZ1" s="1""#, r#"r="ZZ1" s="2""#)
            .replace(r#"r="HUB1" s="1""#, r#"r="HUB1" s="2""#),
    ] {
        assert_eq!(actual(&xml)?.0, xml);
    }
    Ok(())
}

#[test]
fn physical_row_preserves_mixed_styles_and_missing_cells() -> Result<()> {
    let xml = horizontal(MAX_COL, 4)
        .replace(
            "<sheetData>",
            r#"<cols><col min="4" max="4" style="3" width="13"/></cols><sheetData>"#,
        )
        .replace(r#"<c r="B1" s="1"/>"#, r#"<c r="B1" s="2"/>"#)
        .replace(r#"<c r="C1" s="1"/>"#, r#"<c r="C1"><f>A1</f><v>9</v></c>"#);
    let (out, m) = actual(&xml)?;
    assert_eq!((m.rows, m.pinned, m.lossless), (1, 2, MAX_COL - 5));
    assert_eq!(m.count(), m.lossless);
    assert!(out.contains(r#"customHeight="1" s="1" customFormat="1""#));
    assert!(out.contains(r#"<c r="B1" s="2"/><c s="0" r="C1"><f>A1</f><v>9</v></c><c r="D1" s="3"/><c r="XFD1" s="1"/>"#));
    assert_eq!(actual(&out)?.0, out);
    let xml = horizontal(MAX_COL, 0)
        .replace(r#"r="A1" s="2""#, r#"r="A1" s="3""#)
        .replace(r#"ht="18""#, r#"s="2" customFormat="1" ht="18""#);
    let (out, m) = actual(&xml)?;
    assert_eq!(m.rows, 1);
    assert!(out.contains(r#"s="1" customFormat="1" ht="18""#));
    assert!(out.contains(r#"<c r="A1" s="3">"#));
    Ok(())
}

#[test]
fn physical_axes_keep_their_crossing_and_original_row_inheritance() -> Result<()> {
    // The D1 gap inherits XF 2 from row 1, even though D has XF 3.
    // Column F already carries XF 1 and reaches the final row after a gap.
    let xml = horizontal(MAX_COL, 4)
        .replace("A1:XFD1", "A1:XFD1048576")
        .replace(
            "<sheetData>",
            r#"<cols><col min="4" max="4" style="3" width="17"/><col min="6" max="6" style="1" width="19"/></cols><sheetData>"#,
        )
        .replace(r#"ht="18""#, r#"s="2" customFormat="1" ht="18""#)
        .replace(
            "</sheetData>",
            r#"<row r="1048574"><c r="F1048574" s="1"/></row><row r="1048575"><c r="F1048575" s="1"/></row><row r="1048576"><c r="F1048576" s="1"/></row></sheetData>"#,
        );
    let (out, m) = actual(&xml)?;
    assert_eq!((m.rows, m.cols, m.pinned, m.vertical), (1, 0, 1, 2));
    assert_eq!(m.lossless, m.count());
    assert!(out.contains(r#"<c r="D1" s="2"/><c r="F1" s="1"/><c r="XFD1" s="1"/>"#));
    assert!(out.contains(r#"<c r="F1048576" s="1"/>"#));
    assert_eq!(actual(&out)?.0, out);
    Ok(())
}

#[test]
fn same_tail_with_different_endpoints_has_different_semantics() -> Result<()> {
    let xml = horizontal(MAX_COL - 1, 0);
    assert_eq!(actual(&xml)?.1.lossless, 0);
    let xml = horizontal(MAX_COL, 0).replace(r#"r="XFC1" s="1""#, r#"r="XFC1" s="2""#);
    assert_eq!(actual(&xml)?.0, xml);
    // At the physical edge even a short run can be folded.
    let xml = horizontal(MAX_COL, 0);
    let at = xml.find(r#"<c r="XEA1""#).unwrap();
    let xml = xml[..at].replace(r#"s="1""#, r#"s="3""#) + &xml[at..];
    let (out, m) = actual(&xml)?;
    assert!(out.contains(r#"r="XDZ1" s="3""#));
    assert!(!out.contains(r#"r="XEA1""#));
    assert!(m.lossless > 0 && m.lossless < 100 && m.lossless == m.count());
    Ok(())
}

#[test]
fn physical_column_preserves_attributes_and_exceptions() -> Result<()> {
    // Inject the physical limit into a tiny layout to exercise the same
    // split/compensation path without a million-row test allocation.
    let xml = tall()
        .replace(
            "<sheetData>",
            r#"<cols><col min="1" max="5" width="13" hidden="1" style="3"/></cols><sheetData>"#,
        )
        .replace(r#"<c r="B2" s="2"><v>7</v></c>"#, "");
    let mut layout = layout_for(&xml)?;
    let c = &mut layout.columns[2];
    c.tail.end = MAX_ROW;
    c.explicit = MAX_ROW - 1;
    layout.classify();
    assert_eq!(layout.columns[2].target, Some(1));
    let (out, m) = rewrite(&xml, &layout)?;
    assert!(out.contains(r#"<col min="1" max="1" width="13" hidden="1" style="3"/><col min="2" max="2" width="13" hidden="1" style="1"/><col min="3" max="5" width="13" hidden="1" style="3"/>"#));
    assert!(out.contains(r#"<c r="B2" s="3"/><c r="C2" s="2"><v>7</v></c>"#));
    assert_eq!((m.pinned, m.cols), (1, 1));
    assert!(out.contains(r#"<c r="B1" s="2"><v>7</v></c>"#));
    Ok(())
}

#[test]
fn independent_axes_union_and_protected_cells() -> Result<()> {
    let (out, m) = probe(&wide())?;
    assert!(m.horizontal > 0);
    assert!(out.contains(r#"<col min="1" max="10" width="13" style="3"/>"#));
    assert_eq!(probe(&out)?.0, out);
    let xml = wide().replace(
        "</worksheet>",
        r#"<mergeCells><mergeCell ref="C2:D3"/></mergeCells></worksheet>"#,
    );
    let (out, _) = probe(&xml)?;
    assert!(out.contains(r#"<c r="C2" s="1"/><c r="D2" s="1"/>"#));
    let xml = tall().replace(r#"<autoFilter ref="B1:D3"/>"#, "");
    let (out, m) = probe(&xml)?;
    assert!(out.contains(r#"<c r="D4" s="0"><f>1+1</f><v>2</v></c>"#));
    assert_eq!(m.count(), 10);
    assert_eq!(probe(&out)?.1.count(), 0);
    Ok(())
}

#[test]
fn new_column_requires_a_known_width() -> Result<()> {
    for width in ["", r#"<sheetFormatPr defaultColWidth="12"/>"#] {
        let xml = tall().replace("<sheetData>", &format!("{width}<sheetData>"));
        let mut layout = layout_for(&xml)?;
        let c = &mut layout.columns[2];
        c.tail.end = MAX_ROW;
        c.explicit = MAX_ROW;
        layout.classify();
        let (out, m) = rewrite(&xml, &layout)?;
        if width.is_empty() {
            assert_eq!(m.cols, 0);
            assert!(out.contains(r#"r="B7""#));
        } else {
            assert_eq!(m.cols, 1);
            assert!(out.contains(r#"<cols><col min="2" max="2" width="12" style="1"/></cols>"#));
        }
    }
    Ok(())
}

#[test]
fn xf_count_is_checked() {
    let xml = format!(
        r#"<styleSheet xmlns="{NS}"><cellXfs count="2"><xf/><xf fillId="1"/></cellXfs></styleSheet>"#
    );
    assert_eq!(input::styles(xml.as_bytes()).unwrap(), 2);
    assert!(input::styles(xml.replace("count=\"2\"", "count=\"1\"").as_bytes()).is_err());
}

fn source(xml: &str) -> Input<'_, &[u8]> {
    Input::new(xml.as_bytes(), xml.len() as u64, "test", &|_| {}, "scan")
}

#[test]
fn coverage_needs_both_real_witnesses() -> Result<()> {
    let sheet = format!(
        r#"<worksheet xmlns="{NS}"><dimension ref="A1:C4"/><sheetData><row r="1"><c r="C1"><v>9</v></c></row><row r="2"><c r="B2" s="0"/></row><row r="4"><c r="A4"><f>1</f></c></row></sheetData></worksheet>"#
    );
    assert!(Layout::covered(source(&sheet), 4)?);
    assert_eq!(actual(&sheet)?.1.count(), 0);
    for blank in [
        sheet.replace("><v>9</v></c>", r#" s="1"/>"#),
        sheet.replace("><f>1</f></c>", r#" s="1"/>"#),
    ] {
        assert!(!Layout::covered(source(&blank), 4)?);
        assert_eq!(actual(&blank)?.1.inherited, 1);
    }
    Ok(())
}

#[test]
fn repeated_tags_must_match_the_entire_suffix_and_increase() -> Result<()> {
    let mut row = Row::default();
    let raw = br#"<row r="42"><c r="Y42" s="1"/><c r="Z42" s="1"/><c r="AA42" s="1"/><c r="AZ42" s="1"/><c r="ZZ42" s="2"/><c r="AAA42" s="2"/><c r="AAC42" s="2"/><c r="AAD42" s="2"><v>1</v></c><c r="AAE42" s="2" t="s"/></row>"#;
    row.parse(raw, 3, MAX_COL)?;
    let cells: Vec<_> = row.cells.iter().map(|c| (c.col, c.blank)).collect();
    assert_eq!(
        cells,
        [
            (25, Some(1)),
            (26, Some(1)),
            (27, Some(1)),
            (52, Some(1)),
            (702, Some(2)),
            (703, Some(2)),
            (705, Some(2)),
            (706, None),
            (707, None)
        ]
    );
    for bad in ["AAA42", "AAC43", "A1C42", "XFE42"] {
        let invalid = from_utf8(raw)?.replace("AAC42", bad);
        assert!(row.parse(invalid.as_bytes(), 3, MAX_COL).is_err());
    }
    Ok(())
}

#[test]
fn compact_replay_checks_every_omitted_cell() -> Result<()> {
    let xml = wide().replace("B2\" s=\"1\"", "B2\" s=\"0\"");
    let mut views = Sheets::default();
    let mut view = Sheets::start(LARGE);
    let mut layout = Layout::collect(source(&xml), 4, &[], None, 2, &mut view)?;
    views.save("wide", view);
    let stripes = views.replay("wide").unwrap();
    let small = &stripes.data;
    let compact = from_utf8(small)?;
    assert!(!compact.contains("D2\""));
    let mut out = Vec::new();
    let replay = layout.replay(source(compact), stripes, |v| Ok(out.write_all(v)?))?;
    let (expected, summary) = rewrite(&xml, &layout)?;
    assert_eq!(out, expected.as_bytes());
    assert_eq!(replay, Some(summary));
    layout.columns[4].referenced = true;
    assert!(
        layout
            .replay(source(compact), stripes, |_| Ok(()))?
            .is_none()
    );
    assert!(rewrite(&xml, &layout)?.0.contains("D2\""));
    Ok(())
}

#[test]
fn narrow_view_keeps_formulas_links_and_metadata_or_falls_back() -> Result<()> {
    let xml = tall()
        .replace("<f>1+1</f>", "<f>[12]Data!A1</f>")
        .replace("B5\" s=\"1\"", "B5\" s=\"1\" t=\"s\"");
    let mut views = Sheets::default();
    let mut view = Sheets::start(LARGE);
    Layout::collect(source(&xml), 4, &[], None, MIN_DISCARD_RUN, &mut view)?;
    views.save("tall", view);
    let text = from_utf8(views.get("tall").unwrap())?;
    assert!(text.contains("[12]Data!A1") && text.contains("B5\""));
    assert!(!text.contains("C7\""));
    assert!(views.replay("tall").is_none());
    let mut full = Sheets::start(LARGE);
    full.push(&vec![0; LARGE as usize + 1]);
    full.push(b"not a partial view");
    views.save("overflow", full);
    assert!(views.get("overflow").is_none());
    Ok(())
}

fn compare_replay(xml: &str, min: usize, protected: usize) -> Result<Projection> {
    let mut view = Sheets::start(LARGE);
    let mut fast = Layout::collect(source(xml), 4, &[], None, min, &mut view)?;
    let mut slow = Layout::discover(source(xml), 4, &[], None, min)?;
    for layout in [&mut fast, &mut slow] {
        layout.columns[2].protected = protected;
    }
    assert_eq!(fast.candidate(), slow.candidate());
    let (expected, summary) = rewrite(xml, &slow)?;
    let mut output = Vec::new();
    let replay = fast.replay(source(from_utf8(&view.data)?), &view, |v| {
        Ok(output.write_all(v)?)
    })?;
    assert_eq!(replay, Some(summary));
    assert_eq!(output, expected.as_bytes());
    Ok(view)
}

#[test]
fn repeated_rows_match_full_replay_across_boundaries() -> Result<()> {
    let mut xml = format!(r#"<worksheet xmlns="{NS}"><dimension ref="A1:D120"/><sheetData>"#);
    for r in 1..=120 {
        if r == 45 {
            continue;
        }
        xml += &format!(r#"<row r="{r}" spans="1:4">"#);
        for col in ["A", "B", "C", "D"] {
            if col == "A" && (r == 1 || r == 35) {
                xml += &format!(r#"<c r="{col}{r}"><v>5</v></c>"#);
            } else {
                let xf = if col == "B" {
                    0
                } else if r == 72 {
                    2
                } else {
                    1
                };
                xml += &format!(r#"<c r="{col}{r}" s="{xf}"/>"#);
            }
        }
        xml += "</row>";
    }
    xml += "</sheetData></worksheet>";
    for limit in [0, 7, 26, 36, 51, 98, 101, 120] {
        let view = compare_replay(&xml, 6, limit)?;
        assert!(view.repeats.contains(&(10, 34)));
        assert!(view.repeats.contains(&(73, 99)));
        assert!(view.repeats.contains(&(100, 120)));
    }
    let bad = xml.replace("C69", "C68");
    assert!(Layout::collect(source(&bad), 4, &[], None, 6, &mut Sheets::start(LARGE)).is_err());
    Ok(())
}

#[test]
fn wide_tail_prediction_validates_prefix_and_every_address() -> Result<()> {
    let mut xml = format!(r#"<worksheet xmlns="{NS}"><dimension ref="A1:L5"/><sheetData>"#);
    for r in 1..=5 {
        xml += &format!(r#"<row r="{r}" spans="1:12"><c r="A{r}"><v>{r}</v></c>"#);
        for x in 2..=12 {
            let xf = if x == 2 { 0 } else { 1 };
            xml += &format!(r#"<c r="{}{r}" s="{xf}"/>"#, letters(x));
        }
        xml += "</row>";
    }
    xml += "</sheetData></worksheet>";
    let view = compare_replay(&xml, 6, 0)?;
    assert_eq!(view.stripes.len(), 4);
    let changed = xml.replace(r#"<c r="F3" s="1"/>"#, r#"<c r="F3" s="2"/>"#);
    compare_replay(&changed, 6, 0)?;
    let bad = xml.replace("G4", "G5");
    assert!(Layout::collect(source(&bad), 4, &[], None, 6, &mut Sheets::start(LARGE)).is_err());
    let bad = xml.replace("B3", "D3");
    assert!(Layout::collect(source(&bad), 4, &[], None, 6, &mut Sheets::start(LARGE)).is_err());
    Ok(())
}
