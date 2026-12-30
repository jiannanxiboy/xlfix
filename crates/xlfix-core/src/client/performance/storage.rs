//! Account for ZIP members once, regardless of how many cells reference them.
//! Only small internal relationship and drawing records use the existing CRC stream.
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Serialize)]
pub(super) struct Part {
    sheet: usize, // zero denotes shared, unbound or workbook-level content
    kind: &'static str,
    compressed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor: Option<(u32, u32)>,
}

fn kind(path: &str) -> &'static str {
    if path.ends_with(".rels") {
        return "other";
    }
    match path {
        "xl/sharedStrings.xml" => "strings",
        "xl/styles.xml" => "styles",
        "xl/calcChain.xml" => "chain",
        "xl/workbook.xml" => "workbook",
        _ if path.starts_with("xl/worksheets/") && path.ends_with(".xml") => "cells",
        _ if path.starts_with("xl/media/") => {
            match path
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "svg" | "wmf" | "emf"
                | "webp" | "ico" => "image",
                _ => "media",
            }
        }
        _ if path.starts_with("xl/embeddings/") => "embedded",
        _ if path.starts_with("xl/externalLinks/") => "links",
        _ if path.starts_with("xl/pivotCache/") => "cache",
        _ if path.starts_with("xl/pivotTables/") => "pivot",
        _ if path.starts_with("xl/drawings/") || path.starts_with("xl/charts/") => "drawing",
        _ if path.starts_with("xl/comments") || path.starts_with("xl/threadedComments/") => {
            "comments"
        }
        _ => "other",
    }
}

struct Link {
    source: String,
    id: String,
    target: String,
}

type Cell = (u32, u32);

#[derive(Default)]
pub(super) struct Archive {
    members: Vec<(String, u64)>,
    links: Vec<Link>,
    anchors: HashMap<String, HashMap<String, Cell>>,
    capture: Option<String>,
    buffer: Vec<u8>,
    rel_bytes: u64,
    drawing_bytes: u64,
    incomplete: bool,
}

impl Archive {
    pub(super) fn start(&mut self, path: &str, size: u64, compressed: u64) {
        if compressed != 0 {
            self.members.push((path.to_owned(), compressed));
        }
        // Keep the two budgets independent. Missing anchors needn't discard ownership.
        let rels = path.ends_with(".rels")
            && (path.starts_with("xl/worksheets/_rels/")
                || path.starts_with("xl/drawings/_rels/")
                || path.starts_with("xl/charts/_rels/"));
        let used = if rels {
            &mut self.rel_bytes
        } else if path.starts_with("xl/drawings/") && path.ends_with(".xml") {
            &mut self.drawing_bytes
        } else {
            return;
        };
        if size > 0 && size <= super::LIMIT as u64 && *used + size <= 2 << 20 {
            *used += size;
            self.capture = Some(path.to_owned());
            self.buffer.clear();
        } else if rels {
            self.incomplete = true;
        }
    }

    pub(super) fn chunk(&mut self, bytes: &[u8]) {
        if self.capture.is_some() {
            self.buffer.extend_from_slice(bytes);
        }
    }

    pub(super) fn finish_part(&mut self) {
        let Some(path) = self.capture.take() else {
            return;
        };
        let doc = std::str::from_utf8(&self.buffer).ok().and_then(|text| {
            roxmltree::Document::parse_with_options(
                text,
                roxmltree::ParsingOptions {
                    nodes_limit: 32768,
                    ..Default::default()
                },
            )
            .ok()
        });
        if path.ends_with(".rels") {
            if doc
                .as_ref()
                .and_then(|d| collect_links(&mut self.links, &path, d))
                .is_none()
            {
                self.incomplete = true;
            }
        } else if let Some(doc) = doc {
            let mut cells = HashMap::new();
            for node in doc.root_element().children().filter(|n| n.is_element()) {
                if let Some((id, cell)) = image_anchor(node) {
                    cells.entry(id.to_owned()).or_insert(cell);
                }
            }
            self.anchors.insert(path, cells);
        }
    }

    pub(super) fn finish(self, sheets: &HashMap<String, usize>) -> Vec<Part> {
        // Resolve sheet -> drawing -> image/chart -> embedded object, independent
        // of ZIP order. Conflicting owners collapse to zero and stay there.
        let mut owners = HashMap::new();
        let mut positions = HashMap::new();
        if !self.incomplete {
            for dir in ["xl/worksheets/", "xl/drawings/", "xl/charts/"] {
                for edge in self.links.iter().filter(|e| e.source.starts_with(dir)) {
                    let id = sheets
                        .get(&edge.source)
                        .or_else(|| owners.get(edge.source.as_str()))
                        .copied()
                        .unwrap_or(0);
                    owners
                        .entry(edge.target.as_str())
                        .and_modify(|old| {
                            if *old != id {
                                *old = 0;
                            }
                        })
                        .or_insert(id);
                    if let Some(cell) = self.anchors.get(&edge.source).and_then(|m| m.get(&edge.id))
                    {
                        positions.entry(edge.target.as_str()).or_insert(*cell);
                    }
                }
            }
        }
        self.members
            .into_iter()
            .map(|(path, compressed)| {
                let kind = kind(&path);
                let sheet = match kind {
                    "cells" => sheets.get(&path),
                    "image" | "media" | "drawing" | "embedded" | "pivot" | "comments" => {
                        owners.get(path.as_str())
                    }
                    _ => None,
                }
                .copied()
                .unwrap_or(0);
                let anchor = if sheet != 0 && kind == "image" {
                    positions.get(path.as_str()).copied()
                } else {
                    None
                };
                Part {
                    sheet,
                    kind,
                    compressed,
                    anchor,
                }
            })
            .collect()
    }
}

fn collect_links(out: &mut Vec<Link>, path: &str, doc: &roxmltree::Document<'_>) -> Option<()> {
    let (dir, file) = path.strip_suffix(".rels")?.rsplit_once("/_rels/")?;
    let mut seen = HashSet::new();
    for rel in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Relationship"))
    {
        let id = rel.attribute("Id")?;
        if !seen.insert(id) {
            return None;
        }
        if rel.attribute("TargetMode").unwrap_or("Internal") != "Internal"
            || !matches!(
                rel.attribute("Type")?.rsplit('/').next()?,
                "image"
                    | "drawing"
                    | "vmlDrawing"
                    | "chart"
                    | "oleObject"
                    | "package"
                    | "pivotTable"
                    | "comments"
                    | "threadedComment"
                    | "audio"
                    | "video"
                    | "media"
            )
        {
            continue;
        }
        let target = rel.attribute("Target")?;
        if out.len() >= 8192 || id.len() > 128 || target.len() > 1024 || file.len() > 256 {
            return None;
        }
        if let Some(target) = crate::xml::resolve_part(dir, target) {
            out.push(Link {
                source: format!("{dir}/{file}"),
                target,
                id: id.to_owned(),
            });
        }
    }
    Some(())
}

fn image_anchor<'a>(node: roxmltree::Node<'a, '_>) -> Option<(&'a str, Cell)> {
    let from = node.children().find(|n| n.has_tag_name("from"))?;
    let coord = |tag: &str, limit: u32| {
        let n: u32 = from
            .children()
            .find(|n| n.has_tag_name(tag))?
            .text()?
            .trim()
            .parse()
            .ok()?;
        (n < limit).then(|| n + 1)
    };
    let cell = (coord("col", 16384)?, coord("row", 1048576)?);
    let blip = node.descendants().find(|n| n.has_tag_name("blip"))?;
    let id = blip.attributes().find(|a| a.name() == "embed")?.value();
    (id.len() <= 128).then_some((id, cell))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(archive: &mut Archive, path: &str, bytes: u64, data: &str) {
        archive.start(path, data.len() as u64, bytes);
        for chunk in data.as_bytes().chunks(7) {
            archive.chunk(chunk);
        }
        archive.finish_part();
    }

    #[test]
    fn order_independent_ownership_shared_media_and_anchors() {
        let mut z = Archive::default();
        member(&mut z, "xl/media/a.png", 500, "");
        member(&mut z, "xl/media/b.png", 400, "");
        member(&mut z, "xl/embeddings/doc.bin", 200, "");
        member(&mut z, "xl/sharedStrings.xml", 35, "");
        member(&mut z, "xl/worksheets/alpha.xml", 60, "");
        member(
            &mut z,
            "xl/drawings/_rels/items.xml.rels",
            30,
            r#"<Relationships>
          <Relationship Type="p/image" Id="A" Target="../media/a.png"/>
          <Relationship Type="p/image" Id="B" Target="../media/b.png"/>
          </Relationships>"#,
        );
        member(
            &mut z,
            "xl/worksheets/_rels/beta.xml.rels",
            40,
            r#"<Relationships>
          <Relationship Type="p/image" Id="x" Target="/xl/media/b.png"/>
          <Relationship Type="p/image" Id="y" Target="../media/a.png" TargetMode="External"/>
          </Relationships>"#,
        );
        member(
            &mut z,
            "xl/drawings/items.xml",
            65,
            r#"<wsDr xmlns:r="rel"><twoCellAnchor>
          <from><col>3</col><row>14</row></from><pic><blip r:embed="A"/></pic>
          </twoCellAnchor></wsDr>"#,
        );
        member(
            &mut z,
            "xl/worksheets/_rels/alpha.xml.rels",
            70,
            r#"<Relationships>
          <Relationship Type="p/drawing" Id="X" Target="../drawings/items.xml"/>
          <Relationship Type="p/oleObject" Id="Y" Target="../embeddings/doc.bin"/>
          </Relationships>"#,
        );
        let parts = z.finish(&HashMap::from([
            ("xl/worksheets/alpha.xml".into(), 2),
            ("xl/worksheets/beta.xml".into(), 1),
        ]));
        assert_eq!(parts.iter().map(|p| p.compressed).sum::<u64>(), 1400);
        assert_eq!((parts[0].sheet, parts[0].anchor), (2, Some((4, 15))));
        assert_eq!((parts[1].sheet, parts[1].anchor), (0, None));
        assert_eq!((parts[2].kind, parts[2].sheet), ("embedded", 2));
        assert_eq!((parts[3].kind, parts[3].sheet), ("strings", 0));
        assert_eq!((parts[4].kind, parts[4].sheet), ("cells", 2));
        assert_eq!((parts[7].kind, parts[7].sheet), ("drawing", 2));
    }

    #[test]
    fn missing_evidence_keeps_sizes_without_guessing_ownership() {
        let mut z = Archive::default();
        member(&mut z, "xl/media/logo.png", 77, "");
        member(&mut z, "xl/worksheets/unbound.xml", 90, "");
        member(
            &mut z,
            "xl/worksheets/_rels/a.xml.rels",
            40,
            r#"<Relationships>
          <Relationship Type="p/image" Id="a" Target="../media/logo.png"/>
          </Relationships>"#,
        );
        z.start("xl/worksheets/_rels/b.xml.rels", 3 << 20, 5000);
        assert!(z.capture.is_none());
        z.finish_part();
        let parts = z.finish(&HashMap::from([("xl/worksheets/a.xml".into(), 1)]));
        assert!(parts.iter().all(|p| p.sheet == 0));
        assert_eq!(parts.iter().map(|p| p.compressed).sum::<u64>(), 5207);
    }
}
