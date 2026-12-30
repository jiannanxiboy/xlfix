//! Append a Normal style without changing existing indices.
use super::*;
use roxmltree::{Document, Node};

pub(super) type Edits = Vec<(Range<usize>, String)>;

pub(super) fn inspect(z: &mut Archive<'_>, d: &mut Diagnosis, s: &Sink) -> Result<Edits> {
    if z.index_for_name(SS).is_none() {
        return Ok(vec![]);
    }
    let mut f = z.by_name(SS)?;
    let size = f.size();
    let mut xml = String::new();
    let mut base = 0;
    let mut count = 0;
    let mut oversized = false;
    // Large producers can pad the XML declaration. Keep original offsets
    // while bounding the document used to validate indices.
    literals(&mut f, size, SS, "styles", s, &["<cellStyle "], |text| {
        count += text.matches("<cellStyle ").count();
        let mut part = text;
        if xml.is_empty() {
            if base == 0 {
                part = part.trim_start_matches('\u{feff}');
                if part.starts_with("<?xml")
                    && let Some((_, rest)) = part.split_once("?>")
                {
                    part = rest;
                }
            }
            part = part.trim_start();
            base += text.len() - part.len();
        }
        oversized |= xml.len() + part.len() > blocks::LIMIT as usize;
        if !oversized {
            xml.push_str(part);
        }
        Ok(())
    })?;
    let mut edits = Vec::new();
    if !oversized && let Ok(doc) = Document::parse(&xml) {
        let root = doc.root_element();
        count = root
            .descendants()
            .filter(|n| n.has_tag_name("cellStyle"))
            .count();
        if let Some(mut patch) = normal(root, &xml) {
            for (r, _) in &mut patch {
                r.start += base;
                r.end += base;
            }
            edits = patch;
            d.add(
                rules::NORMAL,
                SS,
                1,
                "为默认 XF 恢复内置 Normal；保留原有自定义名称及单元格格式索引",
            );
        }
    }
    d.metrics.insert("named_styles".into(), count);
    Ok(edits)
}

fn collection<'a>(root: Node<'a, 'a>, name: &str, child: &str) -> Option<(Node<'a, 'a>, usize)> {
    let mut nodes = root.children().filter(|n| n.has_tag_name(name));
    let n = nodes.next()?;
    if nodes.next().is_some() || n.tag_name().namespace() != root.tag_name().namespace() {
        return None;
    }
    let mut count = 0;
    for item in n.children().filter(|n| n.is_element()) {
        if !item.has_tag_name(child) || item.tag_name().namespace() != root.tag_name().namespace() {
            return None;
        }
        count += 1;
    }
    if let Some(v) = n.attribute("count")
        && v.parse::<usize>().ok()? != count
    {
        return None;
    }
    Some((n, count))
}

fn normal(root: Node, xml: &str) -> Option<Edits> {
    let (base, xf_count) = collection(root, "cellStyleXfs", "xf")?;
    let (styles, style_count) = collection(root, "cellStyles", "cellStyle")?;
    if !root.has_tag_name("styleSheet")
        || xf_count == 0
        || style_count == 0
        || !matches!(
            root.tag_name().namespace(),
            None | Some(
                "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                    | "http://purl.oclc.org/ooxml/spreadsheetml/main"
            )
        )
    {
        return None;
    }
    for style in styles.children().filter(|n| n.is_element()) {
        if style.attribute("name")?.eq_ignore_ascii_case("Normal")
            || style
                .attribute("builtinId")
                .is_some_and(|v| !matches!(v.parse::<u32>(), Ok(1..)))
            || style.attribute("xfId")?.parse::<usize>().ok()? >= xf_count
        {
            return None;
        }
    }
    let limits = [
        ("fontId", collection(root, "fonts", "font")?.1),
        ("fillId", collection(root, "fills", "fill")?.1),
        ("borderId", collection(root, "borders", "border")?.1),
        ("xfId", xf_count),
    ];
    if limits.iter().any(|&(_, n)| n == 0) {
        return None;
    }
    let cells = if root.children().any(|n| n.has_tag_name("cellXfs")) {
        Some(collection(root, "cellXfs", "xf")?.0)
    } else {
        None
    };
    for group in std::iter::once(base).chain(cells) {
        for xf in group.children().filter(|n| n.is_element()) {
            for (key, limit) in limits {
                if let Some(v) = xf.attribute(key)
                    && v.parse::<usize>().ok()? >= limit
                {
                    return None;
                }
            }
        }
    }
    let prefix = root
        .tag_name()
        .namespace()
        .and_then(|ns| root.lookup_prefix(ns))
        .map_or(String::new(), |p| format!("{p}:"));
    let mut edits = vec![];
    for (node, n) in [(styles, style_count), (base, xf_count)] {
        if let Some(attr) = node.attribute_node("count") {
            edits.push((attr.range_value(), (n + 1).to_string()));
        }
    }
    let at = base.range().start + xml[base.range()].rfind("</")?;
    edits.push((
        at..at,
        format!(r#"<{prefix}xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>"#),
    ));
    let at = styles.first_element_child()?.range().start;
    edits.push((
        at..at,
        format!(r#"<{prefix}cellStyle name="Normal" xfId="{xf_count}" builtinId="0"/>"#),
    ));
    edits.sort_unstable_by_key(|e| e.0.start);
    Some(edits)
}
