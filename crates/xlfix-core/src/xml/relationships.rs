//! Resolve internal relationships and reconstruct local query bindings.
use super::Archive;
use super::blanks::letters;
use super::names;
use anyhow::{Context, Result};
use std::io::Read;

// Resolve package part names, never filesystem paths or external URLs.
pub(crate) fn resolve(dir: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.contains(['\\', ':', '?', '#']) || target.ends_with('/') {
        return None;
    }
    let mut parts: Vec<_> = if target.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    for part in target.strip_prefix('/').unwrap_or(target).split('/') {
        match part {
            "" => return None,
            "." => (),
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub(super) fn read(z: &mut Archive<'_>, name: &str) -> Result<String> {
    let mut t = String::new();
    z.by_name(name)?.read_to_string(&mut t)?;
    Ok(t)
}

// A leftover mock file in the ZIP says nothing about a different control.
// Follow both IDs, and reject missing, duplicate or ambiguous declarations.
pub(super) fn placeholder(z: &mut Archive<'_>) -> Result<Option<std::ops::Range<usize>>> {
    const BIN: &str = "xl/activeX/activeX1.bin";
    const OCX: &str = "xl/activeX/activeX1.xml";
    const SHEET_RELS: &str = "xl/worksheets/_rels/sheet1.xml.rels";
    const OCX_RELS: &str = "xl/activeX/_rels/activeX1.xml.rels";
    if z.index_for_name(BIN).is_none() || z.by_name(BIN)?.size() != 6 || read(z, BIN)? != "binary" {
        return Ok(None);
    }
    for part in [OCX, OCX_RELS, SHEET_RELS, super::ONE] {
        if z.index_for_name(part).is_none() || z.by_name(part)?.size() > super::blocks::LIMIT {
            return Ok(None);
        }
    }
    let sheet = read(z, super::ONE)?;
    let sheet_rels = read(z, SHEET_RELS)?;
    let ocx = read(z, OCX)?;
    let ocx_rels = read(z, OCX_RELS)?;
    Ok(control_declaration(&sheet, &sheet_rels, &ocx, &ocx_rels))
}

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn relationship(xml: &str, id: &str, kind: &str, external: bool) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let mut matches = doc
        .root_element()
        .children()
        .filter(|n| n.attribute("Id") == Some(id));
    let rel = matches.next()?;
    if matches.next().is_some()
        || !rel.has_tag_name("Relationship")
        || !(rel.attribute("Type")? == format!("{REL}/{kind}")
            || (kind == "oleObject"
                && rel.attribute("Type")?
                    == "http://schemas.microsoft.com/office/2006/relationships/oleObject"))
        || rel.attribute("TargetMode").unwrap_or("Internal")
            != if external { "External" } else { "Internal" }
    {
        return None;
    }
    Some(rel.attribute("Target")?.to_owned())
}

fn control_declaration(
    sheet: &str,
    sheet_rels: &str,
    ocx: &str,
    ocx_rels: &str,
) -> Option<std::ops::Range<usize>> {
    let doc = roxmltree::Document::parse(sheet).ok()?;
    let root = doc.root_element();
    let mut groups = root.children().filter(|n| n.has_tag_name("controls"));
    let group = groups.next()?;
    let control = group.first_child()?;
    if !root.has_tag_name("worksheet")
        || groups.next().is_some()
        || group.attributes().len() != 0
        || control.next_sibling().is_some()
        || !control.has_tag_name("control")
        || control.has_children()
        || control.attributes().len() != 1
        || group.tag_name().namespace() != root.tag_name().namespace()
        || control.tag_name().namespace() != root.tag_name().namespace()
    {
        return None;
    }
    let target = relationship(
        sheet_rels,
        control.attribute((REL, "id"))?,
        "control",
        false,
    )?;
    let ax = roxmltree::Document::parse(ocx).ok()?;
    let obj = ax.root_element();
    if resolve("xl/worksheets", &target)? != "xl/activeX/activeX1.xml"
        || !obj.has_tag_name("ocx")
        || relationship(ocx_rels, obj.attribute((REL, "id"))?, "oleObject", true)?
            != r"C:\temp\mock.ocx"
    {
        return None;
    }
    let declaration = &sheet[group.range()];
    (declaration.len() < super::BLOCK && sheet.matches(declaration).count() == 1)
        .then_some(group.range())
}

pub(super) fn targets(
    z: &mut Archive<'_>,
    path: &str,
    kind: &str,
) -> Result<Vec<(String, String)>> {
    if z.index_for_name(path).is_none() {
        return Ok(vec![]);
    }
    let xml = read(z, path)?;
    let doc = roxmltree::Document::parse(&xml)?;
    Ok(doc
        .root_element()
        .children()
        .filter_map(|n| {
            if n.attribute("TargetMode") == Some("External")
                || n.attribute("Type")?.rsplit('/').next()? != kind
            {
                return None;
            }
            Some((
                n.attribute("Id")?.to_owned(),
                n.attribute("Target")?.to_owned(),
            ))
        })
        .collect())
}
pub(super) fn has_queries(z: &Archive<'_>) -> bool {
    z.file_names().any(|p| {
        p.rsplit_once('/')
            .is_some_and(|(dir, _)| dir == "xl/queryTables")
    })
}

pub(super) fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

pub(super) fn coordinate(value: &str) -> Option<(usize, usize)> {
    let value = value.strip_prefix('$').unwrap_or(value);
    let n = value.bytes().take_while(u8::is_ascii_uppercase).count();
    if !(1..=3).contains(&n) {
        return None;
    }
    let col = value[..n]
        .bytes()
        .fold(0usize, |a, b| a * 26 + usize::from(b - b'A' + 1));
    let digits = value[n..].strip_prefix('$').unwrap_or(&value[n..]);
    let row: usize = digits.parse().ok()?;
    (col <= 16384
        && digits.bytes().all(|c| c.is_ascii_digit())
        && !digits.starts_with('0')
        && (1..=1048576).contains(&row))
    .then_some((col, row))
}

fn bound_range(table: roxmltree::Node, query: roxmltree::Node) -> Option<String> {
    if !table.has_tag_name("table") || table.attribute("tableType")? != "queryTable" {
        return None;
    }
    let (a, b) = table.attribute("ref")?.split_once(':')?;
    let (first, top) = coordinate(a)?;
    let (last, bottom) = coordinate(b)?;
    let width = last.checked_sub(first)? + 1;
    let mut refreshes = query
        .children()
        .filter(|n| n.has_tag_name("queryTableRefresh"));
    let refresh = refreshes.next()?;
    let left: usize = refresh
        .attribute("unboundColumnsLeft")
        .unwrap_or("0")
        .parse()
        .ok()?;
    let right: usize = refresh
        .attribute("unboundColumnsRight")
        .unwrap_or("0")
        .parse()
        .ok()?;
    if top > bottom || refreshes.next().is_some() || left.checked_add(right)? >= width {
        return None;
    }
    let fields: Vec<_> = refresh
        .descendants()
        .filter(|n| n.has_tag_name("queryTableField"))
        .collect();
    let cols: Vec<_> = table
        .descendants()
        .filter(|n| n.has_tag_name("tableColumn"))
        .collect();
    if fields.len() != width || (!cols.is_empty() && cols.len() != width) {
        return None;
    }
    for list in refresh
        .children()
        .filter(|n| n.has_tag_name("queryTableFields"))
        .chain(table.children().filter(|n| n.has_tag_name("tableColumns")))
    {
        if let Some(count) = list.attribute("count")
            && count.parse::<usize>().ok()? != width
        {
            return None;
        }
    }
    // Resolve by column ID when supplied. Otherwise only accept positional fields.
    for list in [&fields, &cols] {
        let mut ids = std::collections::HashSet::new();
        for item in list {
            if let Some(id) = item.attribute("id")
                && !ids.insert(id.parse::<u32>().ok()?)
            {
                return None;
            }
        }
        if !ids.is_empty() && ids.len() != list.len() {
            return None;
        }
    }
    let mut by_id = std::collections::HashMap::new();
    for f in &fields {
        if let Some(id) = f.attribute("tableColumnId")
            && by_id.insert(id, *f).is_some()
        {
            return None;
        }
    }
    if !by_id.is_empty() && by_id.len() != width {
        return None;
    }
    for (i, &positional) in fields.iter().enumerate() {
        let field = if by_id.is_empty() {
            positional
        } else {
            by_id.remove(cols.get(i)?.attribute("id")?)?
        };
        if let Some(id) = cols.get(i).and_then(|c| c.attribute("queryTableFieldId"))
            && field.attribute("id") != Some(id)
        {
            return None;
        }
        let bound = match field.attribute("dataBound") {
            None | Some("1" | "true") => true,
            Some("0" | "false") => false,
            _ => return None,
        };
        if bound != (left..width - right).contains(&i) {
            return None;
        }
    }
    Some(format!(
        "${}${top}:${}${bottom}",
        letters(first + left),
        letters(last - right)
    ))
}

pub(super) fn insert_bindings(xml: &mut String, bindings: &str) -> Result<()> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let group = root.children().find(|n| n.has_tag_name("definedNames"));
    let prefix = root
        .tag_name()
        .namespace()
        .and_then(|ns| root.lookup_prefix(ns))
        .map_or(String::new(), |p| format!("{p}:"));
    let items = bindings
        .replace("<definedName ", &format!("<{prefix}definedName "))
        .replace("</definedName>", &format!("</{prefix}definedName>"));
    if let Some(n) = group {
        let range = n.range();
        let raw = &xml[range.clone()];
        if !raw.ends_with("/>") {
            let end = range.start + raw.rfind("</").context("missing definedNames end")?;
            xml.insert_str(end, &items);
        } else {
            let tag = raw[1..].split([' ', '/', '\n', '\t', '\r']).next().unwrap();
            let tail = format!(">{items}</{tag}>");
            xml.replace_range(range.end - 2..range.end, &tail);
        }
    } else {
        let pos = root
            .children()
            .filter(|n| {
                matches!(
                    n.tag_name().name(),
                    "sheets" | "functionGroups" | "externalReferences"
                )
            })
            .map(|n| n.range().end)
            .next_back()
            .context("missing sheets")?;
        xml.insert_str(
            pos,
            &format!("<{prefix}definedNames>{items}</{prefix}definedNames>"),
        );
    }
    Ok(())
}

pub(super) fn query(z: &mut Archive<'_>, w: &str) -> Result<String> {
    if !has_queries(z) {
        return Ok(String::new());
    }
    let doc = roxmltree::Document::parse(w)?;
    let sheets = targets(z, "xl/_rels/workbook.xml.rels", "worksheet")?;
    let mut result = String::new();
    let mut bindings = std::collections::BTreeMap::new();
    let root = doc.root_element();
    if !root.has_tag_name("workbook")
        || root.children().filter(|n| n.has_tag_name("sheets")).count() != 1
        || root
            .children()
            .filter(|n| n.has_tag_name("definedNames"))
            .any(|n| n.tag_name().namespace() != root.tag_name().namespace())
        || root
            .children()
            .filter(|n| n.has_tag_name("definedNames"))
            .count()
            > 1
    {
        return Ok(result);
    }
    for (index, node) in root
        .children()
        .filter(|n| n.has_tag_name("sheets"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("sheet"))
        .enumerate()
    {
        let Some(id) = node.attributes().find(|a| a.name() == "id") else {
            continue;
        };
        let mut matches = sheets.iter().filter(|(k, _)| k == id.value());
        let Some((_, target)) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        let Some(sheet) = resolve("xl", target) else {
            continue;
        };
        for (_, path) in targets(z, &rels_path(&sheet), "table")? {
            let Some(table) = resolve(sheet.rsplit_once('/').map_or("", |v| v.0), &path) else {
                continue;
            };
            let links = targets(z, &rels_path(&table), "queryTable")?;
            if links.len() != 1 {
                continue;
            }
            let Some(query) = resolve(table.rsplit_once('/').map_or("", |v| v.0), &links[0].1)
            else {
                continue;
            };
            if !query.starts_with("xl/queryTables/")
                || z.index_for_name(&query).is_none()
                || z.index_for_name(&table).is_none()
            {
                continue;
            }
            let xml = read(z, &query)?;
            let q = roxmltree::Document::parse(&xml)?;
            let Some(name) = q.root_element().attribute("name") else {
                continue;
            };
            if !q.root_element().has_tag_name("queryTable") || !names::query_name(name) {
                continue;
            }
            let key = name.to_uppercase();
            if doc.descendants().any(|n| {
                n.tag_name().name() == "definedName"
                    && n.attribute("localSheetId")
                        .and_then(|v| v.parse::<usize>().ok())
                        .is_none_or(|s| s == index)
                    && n.attribute("name").is_some_and(|x| x.to_uppercase() == key)
            }) {
                continue;
            }
            // Reserve even unsupported tables. Another claim to this
            // local name cannot resolve an ambiguous binding.
            if bindings.insert((index, key.clone()), None).is_some() {
                continue;
            }
            let xml = read(z, &table)?;
            let t = roxmltree::Document::parse(&xml)?;
            let Some(range) = bound_range(t.root_element(), q.root_element()) else {
                continue;
            };
            let title = node
                .attribute("name")
                .context("missing sheet name")?
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('\'', "''");
            let binding = format!(
                r#"<definedName name="{name}" localSheetId="{index}" hidden="1">'{title}'!{range}</definedName>"#,
            );
            bindings.insert((index, key), Some(binding));
        }
    }
    for binding in bindings.into_values().flatten() {
        result.push_str(&binding);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn query_binding_follows_relationships_and_scope() -> Result<()> {
        for name in [
            "查询区域",
            "IQ_Report",
            "ExternalData_6",
            "A1",
            "R1C1",
            "bad name",
            "_xlnm.Print_Area",
        ] {
            let mut file = tempfile::tempfile()?;
            let mut zip = ZipWriter::new(&mut file);
            let mut part = |path: &str, text: &str| -> Result<()> {
                zip.start_file(path, SimpleFileOptions::default())?;
                zip.write_all(text.as_bytes())?;
                Ok(())
            };
            part(
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Id='s' Type='/worksheet' Target='worksheets/s.xml'/></Relationships>",
            )?;
            part(
                "xl/worksheets/_rels/s.xml.rels",
                "<Relationships><Relationship Id='t' Type='/table' Target='../tables/t.xml'/></Relationships>",
            )?;
            part(
                "xl/tables/_rels/t.xml.rels",
                "<Relationships><Relationship Id='q' Type='/queryTable' Target='../queryTables/q.xml'/></Relationships>",
            )?;
            part(
                "xl/tables/t.xml",
                "<table tableType='queryTable' ref='A1:B8'/>",
            )?;
            part(
                "xl/queryTables/q.xml",
                &format!(
                    "<queryTable name='{name}'><queryTableRefresh unboundColumnsRight='1'><queryTableField/><queryTableField dataBound='0'/></queryTableRefresh></queryTable>"
                ),
            )?;
            zip.finish()?;
            let mut z = crate::xml::shared::open(&mut file)?;
            for scope in ["localSheetId='1'", "localSheetId='0'", ""] {
                let wb = format!(
                    "<workbook><sheets><sheet name='Data' id='s'/><sheet name='Other' id='o'/></sheets><definedNames><definedName name='{}' {scope}>42</definedName></definedNames></workbook>",
                    name.to_lowercase()
                );
                let binding = query(&mut z, &wb)?;
                if scope == "localSheetId='1'"
                    && matches!(name, "查询区域" | "IQ_Report" | "ExternalData_6")
                {
                    assert_eq!(
                        binding,
                        format!(
                            r#"<definedName name="{name}" localSheetId="0" hidden="1">'Data'!$A$1:$A$8</definedName>"#
                        )
                    );
                } else {
                    assert!(binding.is_empty(), "{binding}");
                }
            }
        }
        Ok(())
    }
}
