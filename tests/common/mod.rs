use anyhow::Result;
use std::{fs::File, io::Write, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

pub fn fixture(path: &Path, definitions: &str, body: &str, padding: usize) -> Result<String> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let mut part = |name: &str, xml: &str| -> Result<()> {
        // Give small name edits room for Office's ZIP header padding. The
        // growth / rollback tests construct their own tightly compressed input.
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )?;
        zip.write_all(xml.as_bytes())?;
        Ok(())
    };
    let filler = (0..padding)
        .map(|i| format!(r#"<definedName name="Keep_{i}">1</definedName>"#))
        .collect::<String>();
    let wb = format!(
        r#"<workbook xmlns:r="urn:r" xmlns:m="urn:m"><sheets><sheet name="SheetA" r:id="r2"/><sheet name="中文 B" r:id="r1"/></sheets><definedNames>{definitions}{filler}</definedNames></workbook>"#
    );
    part("xl/workbook.xml", &wb)?;
    part(
        "xl/_rels/workbook.xml.rels",
        r#"<Relationships><Relationship Id="r1" Type="urn:/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="r2" Type="urn:/worksheet" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#,
    )?;
    part(
        "xl/worksheets/sheet1.xml",
        &format!("<worksheet>{body}</worksheet>"),
    )?;
    part("xl/worksheets/sheet2.xml", "<worksheet/>")?;
    part(
        "xl/sharedStrings.xml",
        "<sst><si><t>Plain 旧名称</t></si></sst>",
    )?;
    part(
        "xl/externalLinks/externalLink1.xml",
        r#"<externalBook><sheetName val="Cache"/></externalBook>"#,
    )?;
    part(
        "xl/charts/chart1.xml",
        r#"<c:chart xmlns:c="urn:c"><c:f>图表名</c:f></c:chart>"#,
    )?;
    part(
        "xl/tables/table1.xml",
        "<table><calculatedColumnFormula>TableKey</calculatedColumnFormula></table>",
    )?;
    zip.finish()?;
    Ok(wb)
}
