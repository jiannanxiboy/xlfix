use super::*;
use anyhow::Context;
use std::{collections::BTreeMap, io::SeekFrom};
mod views;
type Patch = (u64, u16, u16);
pub enum Book {
    Rebuild,
    Patch {
        len: u64,
        patches: Vec<Patch>,
        views: views::Patches,
    },
}
impl Book {
    pub(crate) fn display(&self) -> client::Display {
        let mut display = client::Display::new();
        if let Book::Patch { views, .. } = self {
            for (object, (_, _, label)) in views {
                display.insert(
                    object.clone(),
                    client::ObjectInfo {
                        label: label.clone(),
                        blank_range: None,
                        formats_reset: None,
                    },
                );
            }
        }
        display
    }
}
fn word(v: &[u8]) -> u16 {
    u16::from_le_bytes([v[0], v[1]])
}
// Only the current BIFF record is buffered. SST continuation records are
// consumed by the same cursor, so patch positions remain stream-relative.
struct Cursor<'a> {
    reader: std::io::BufReader<&'a mut dyn Read>,
    data: Vec<u8>,
    at: usize,
    end: u64,
    size: u64,
    s: &'a Sink<'a>,
    stage: &'static str,
}
impl Cursor<'_> {
    fn record(&mut self) -> Result<u16> {
        let mut header = [0; 4];
        self.reader
            .read_exact(&mut header)
            .context("truncated BIFF header")?;
        let id = word(&header);
        ensure!(id != 47, "encrypted BIFF");
        self.data.resize(word(&header[2..]) as usize, 0);
        self.reader
            .read_exact(&mut self.data)
            .context("truncated BIFF")?;
        self.at = 0;
        let prev = self.end;
        self.end += 4 + self.data.len() as u64;
        ensure!(self.end <= self.size, "BIFF stream size mismatch");
        if self.end >> 20 != prev >> 20 {
            emit(self.s, self.stage, "Workbook", self.end, self.size, "bytes");
        }
        Ok(id)
    }
    fn next(&mut self) -> Result<()> {
        ensure!(self.record()? == 60, "missing Continue");
        Ok(())
    }
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        if self.at == self.data.len() {
            self.next()?;
        }
        let start = self.at;
        self.at += n;
        self.data.get(start..self.at).context("split BIFF field")
    }
    fn skip(&mut self, mut n: usize, mut width: usize, chars: bool) -> Result<()> {
        while n > 0 {
            if self.at == self.data.len() {
                self.next()?;
                if chars {
                    width = 1 + (self.take(1)?[0] & 1) as usize
                }
            }
            let k = n.min((self.data.len() - self.at) / width);
            ensure!(k != 0, "invalid continuation");
            self.take(k * width)?;
            n -= k;
        }
        Ok(())
    }
}
fn walk(
    reader: &mut dyn Read,
    size: u64,
    stage: &'static str,
    s: &Sink,
    mut visit: impl FnMut(u16, &mut Cursor) -> Result<()>,
) -> Result<()> {
    let mut c = Cursor {
        reader: std::io::BufReader::with_capacity(64 << 10, reader),
        data: vec![],
        at: 0,
        end: 0,
        size,
        s,
        stage,
    };
    let (mut sheets, mut ends) = (0, 0);
    emit(s, stage, "Workbook", 0, size, "bytes");
    loop {
        let first = c.end == 0;
        let id = c.record()?;
        if first {
            ensure!(
                id == 2057 && c.data.len() == 16 && c.data.starts_with(&[0, 6]),
                "expected BIFF8"
            );
        }
        if id == 133 {
            sheets += 1;
        }
        visit(id, &mut c)?;
        if id == 10 {
            ends += 1;
            if ends == sheets + 1 {
                break;
            }
        }
    }
    ensure!(sheets > 0, "expected complete BIFF8");
    emit(s, stage, "Workbook", size, size, "bytes");
    Ok(())
}

fn rich(c: &mut Cursor, s: &Sink) -> Result<Vec<Patch>> {
    web_step!(Strings);
    let total = u32::from_le_bytes(c.take(8)?[4..].try_into()?);
    let mut patches = vec![];
    for i in 0..total {
        if i % 512 == 0 {
            emit(s, "scan", "SST", i as u64, total as u64, "strings")
        }
        let len = word(c.take(2)?) as usize;
        let flags = c.take(1)?[0];
        let count = if flags & 8 != 0 { word(c.take(2)?) } else { 0 };
        let extra = if flags & 4 != 0 {
            u32::from_le_bytes(c.take(4)?.try_into()?)
        } else {
            0
        };
        c.skip(len, 1 + (flags & 1) as usize, true)?;
        let mut runs = Vec::new();
        for _ in 0..count {
            let v = c.take(4)?;
            let (start, font) = (word(v), word(&v[2..]));
            let pos = c.end - (c.data.len() - c.at) as u64 - 4;
            runs.push((pos, start, font))
        }
        if runs.windows(2).any(|w| w[0].1 >= w[1].1) {
            let mut fonts = BTreeMap::new();
            for &(_, start, font) in &runs {
                ensure!(
                    (start as usize) < len
                        && fonts.insert(start, font).is_none_or(|old| old == font),
                    "conflicting rich text runs in SST {i}"
                );
            }
            // Preserve all BIFF offsets by splitting equal-font spans without changing appearance.
            let first = *fonts.keys().next().unwrap();
            for j in first..len as u16 {
                if fonts.len() == runs.len() {
                    break;
                }
                let f = *fonts.range(..=j).next_back().unwrap().1;
                fonts.insert(j, f);
            }
            ensure!(fonts.len() == runs.len(), "cannot preserve run length");
            for ((at, _, _), (start, font)) in runs.into_iter().zip(fonts) {
                patches.push((at, start, font))
            }
            emit(s, "rich-run", &format!("SST[{i}]"), 1, 1, "strings");
        }
        c.skip(extra as usize, 1, false)?;
    }
    emit(s, "scan", "SST", total as u64, total as u64, "strings");
    Ok(patches)
}
// Present just the repaired directory sector to the CFB reader. The source
// is never written and the remaining sectors are read directly from disk.
struct DirectoryView<'a> {
    file: &'a mut File,
    pos: u64,
    start: u64,
    sector: [u8; 512],
}
impl Seek for DirectoryView<'_> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.pos = self.file.seek(pos)?;
        Ok(self.pos)
    }
}
impl Read for DirectoryView<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        let begin = self.start.max(self.pos);
        let end = (self.start + 512).min(self.pos + n as u64);
        if begin < end {
            buf[(begin - self.pos) as usize..(end - self.pos) as usize].copy_from_slice(
                &self.sector[(begin - self.start) as usize..(end - self.start) as usize],
            );
        }
        self.pos += n as u64;
        Ok(n)
    }
}

// Use the same narrow directory recovery as the scanner for damaged BIFF8.
pub(crate) fn inspect_container(f: &mut File) -> Result<()> {
    use crate::client::{Code, Stage};
    if let Ok(ole) = cfb::CompoundFile::open(&mut *f) {
        for entry in ole.walk() {
            let name = entry.name().to_ascii_lowercase();
            match name.as_str() {
                "encryptedpackage" | "encryptioninfo" => {
                    anyhow::bail!(Code::Encrypted.at(Stage::Inspect))
                }
                "vba" | "_vba_project_cur" => anyhow::bail!(Code::MacroEnabled.at(Stage::Inspect)),
                "book" => anyhow::bail!(Code::UnsupportedBiff.at(Stage::Inspect)),
                _ if name.contains("digitalsignature") || name.contains("digital-signature") => {
                    anyhow::bail!(Code::Signed.at(Stage::Inspect))
                }
                _ => {}
            }
        }
        ensure!(
            ole.is_stream("Workbook"),
            Code::UnsupportedFormat.at(Stage::Inspect)
        );
    }
    f.rewind()?;
    workbook(f, |r, len| {
        let mut r = std::io::BufReader::new(r);
        let mut header = [0; 4];
        let mut pos = 0;
        let mut record = vec![0; u16::MAX as usize];
        while pos < len {
            r.read_exact(&mut header)?;
            let id = word(&header);
            let size = word(&header[2..]) as usize;
            ensure!(id != 47, Code::Encrypted.at(Stage::Inspect));
            r.read_exact(&mut record[..size])?;
            if pos == 0 {
                ensure!(
                    id == 0x809 && size >= 4 && word(&record) == 0x600 && word(&record[2..]) == 5,
                    Code::UnsupportedBiff.at(Stage::Inspect)
                );
            }
            if id == 10 {
                return Ok(());
            }
            pos += size as u64 + 4;
            #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
            if pos >> 20 != (pos - size as u64 - 4) >> 20 {
                crate::client::trace::observe("biff-container", pos, len);
            }
        }
        anyhow::bail!(Code::Corrupt.at(Stage::Inspect))
    })?;
    Ok(())
}

fn workbook(f: &mut File, visit: impl FnOnce(&mut dyn Read, u64) -> Result<()>) -> Result<bool> {
    match cfb::CompoundFile::open(&mut *f) {
        Ok(mut ole) => {
            let mut stream = ole.open_stream("Workbook")?;
            let len = stream.len();
            visit(&mut stream, len)?;
        }
        Err(err) => {
            f.rewind()?;
            let mut header = [0; 512];
            f.read_exact(&mut header)?;
            ensure!(word(&header[30..]) == 9, "{err}");
            let start = (1 + u32::from_le_bytes(header[48..52].try_into()?) as u64) * 512;
            f.seek(SeekFrom::Start(start))?;
            let mut dir = [0; 512];
            f.read_exact(&mut dir).context("directory")?;
            ensure!(
                dir[66] == 5
                    && dir[68..76] == [0; 8]
                    && dir[76] == 1
                    && dir[128..144] == *b"W\0o\0r\0k\0b\0o\0o\0k\0"
                    && dir[196..208] == [0; 12],
                "{err}"
            );
            dir[68..76].fill(255);
            dir[196..208].fill(255);
            f.rewind()?;
            let mut ole = cfb::CompoundFile::open(DirectoryView {
                file: f,
                pos: 0,
                start,
                sector: dir,
            })?;
            let mut stream = ole.open_stream("Workbook")?;
            let len = stream.len();
            visit(&mut stream, len)?;
            return Ok(true);
        }
    }
    Ok(false)
}
// Rebuild does not copy the name, link or shared-formula tables. Accept only
// self-contained numeric RPN expressions with one final stack value.
fn numeric_formula(record: &[u8]) -> bool {
    if !(23..=8224).contains(&record.len())
        || word(&record[20..]) as usize != record.len() - 22
        || word(&record[14..]) & 8 != 0
        || !f64::from_le_bytes(record[6..14].try_into().unwrap()).is_finite()
    {
        return false;
    }
    let mut tokens = &record[22..];
    let mut depth = 0;
    while let Some((&token, rest)) = tokens.split_first() {
        let bytes = match token {
            0x1e if rest.len() >= 2 => {
                depth += 1;
                2
            }
            0x1f if rest.len() >= 8
                && f64::from_le_bytes(rest[..8].try_into().unwrap()).is_finite() =>
            {
                depth += 1;
                8
            }
            0x03..=0x07 if depth >= 2 => {
                depth -= 1;
                0
            }
            0x12..=0x15 if depth >= 1 => 0,
            _ => return false,
        };
        tokens = &rest[bytes..];
    }
    depth == 1
}

pub fn scan(f: &mut File, d: &mut Diagnosis, scope: Scope, s: &Sink) -> Result<Book> {
    let mut len = 0;
    let mut counts = [0usize; 6];
    let mut zero_xfs = true;
    let mut has_font = false;
    let mut supported = true;
    let mut only_additions = true;
    let mut runs = None;
    let mut views = (scope >= rules::NORMAL_VIEW.scope).then(views::Scan::default);
    let repaired = workbook(f, |r, size| {
        len = size;
        walk(r, size, "biff", s, |id, c| {
            let v = c.data.as_slice();
            if let Some(scan) = &mut views
                && !scan.observe(id, c.end - v.len() as u64 - 4, v)
            {
                views = None;
            }
            match id {
                133 => counts[0] += 1,
                6 => counts[1] += 1,
                515 => counts[2] += 1,
                224 => {
                    counts[3] += 1;
                    zero_xfs &= v == [0; 16];
                }
                24 => counts[4] += 1,
                253 => counts[5] += 1,
                49 => has_font = true,
                _ => {}
            }
            supported = supported
                && match id {
                    0x809 | 66 | 19 | 0x1ae | 23 | 24 | 224 | 10 | 512 => true,
                    133 => v.len() >= 8 && v[5] == 0,
                    93 => v == [21, 0, 18, 0],
                    6 => {
                        only_additions &= v.last() == Some(&3) && v.len() == 29;
                        numeric_formula(v)
                    }
                    515 => v.len() == 14,
                    _ => false,
                };
            if id == 252 && runs.is_none() {
                runs = Some(rich(c, s)?);
                web_step!(Biff);
            }
            Ok(())
        })
    })?;
    if repaired {
        d.metrics.insert("directory_zero_links".into(), 5);
    }
    for (key, n) in ["sheets", "formulas", "numbers", "xf", "names", "label_sst"]
        .into_iter()
        .zip(counts)
    {
        d.metrics.insert(key.into(), n);
    }
    let patches = if let Some(p) = runs {
        d.add(
            rules::SST_RUNS,
            "Workbook/SST",
            p.len(),
            "重排重复字体区段，保留文本、字体与原偏移；打开所必需",
        );
        p
    } else {
        vec![]
    };
    if d.metrics["xf"] > 0 && zero_xfs && !has_font {
        ensure!(supported, "unsupported records in damaged XF workbook");
        d.add(
            rules::REBUILD_BIFF,
            "Workbook",
            d.metrics["xf"],
            if only_additions {
                "重建 BIFF8，保留工作表、数值及加法公式；使用默认样式，丢弃名称、外链和残缺对象"
            } else {
                "重建 BIFF8，保留工作表、数值及常量算术公式；使用默认样式，丢弃名称、外链和残缺对象"
            },
        );
        return Ok(Book::Rebuild);
    }
    let views = views
        .filter(|_| !repaired)
        .map(|scan| scan.finish(d))
        .unwrap_or_default();
    Ok(Book::Patch {
        len,
        patches,
        views,
    })
}
fn push(o: &mut Vec<u8>, id: u16, v: &[u8]) {
    o.extend(id.to_le_bytes());
    o.extend((v.len() as u16).to_le_bytes());
    o.extend(v)
}
fn rebuild(input: &mut File, output: &mut (impl Write + Seek), s: &Sink) -> Result<()> {
    let mut out = vec![];
    let mut offsets = Vec::new();
    let mut sheet = 0;
    let mut cells = Vec::new();
    workbook(input, |r, size| {
        walk(r, size, "biff-rebuild", s, |id, c| {
            let v = c.data.as_slice();
            match id {
                2057 => {
                    if sheet > 0 {
                        let j = *offsets.get(sheet - 1).context("unexpected BOF")?;
                        let pos = output.stream_position()?;
                        let offset = u32::try_from(pos).context("BIFF offset overflow")?;
                        output.seek(SeekFrom::Start(j))?;
                        output.write_all(&offset.to_le_bytes())?;
                        output.seek(SeekFrom::Start(pos))?;
                    }
                    let mut bof = *b"\x00\x06\x05\x00\xbb\x0d\xcc\x07\0\0\0\0\x06\0\0\0";
                    if sheet > 0 {
                        bof[2] = 16
                    }
                    push(&mut out, 2057, &bof);
                    if sheet == 0 {
                        push(&mut out, 66, &[176, 4]);
                        push(
                            &mut out,
                            61,
                            &[
                                224, 1, 90, 0, 207, 63, 78, 42, 56, 0, 0, 0, 0, 0, 1, 0, 88, 2,
                            ],
                        );
                        push(
                            &mut out,
                            49,
                            b"\xc8\0\0\0\xff\x7f\x90\x01\0\0\0\0\x01\0\x05\0Arial",
                        );
                        for i in 0..17 {
                            let mut xf = [0; 20];
                            xf[4..6].copy_from_slice(if i == 16 { &[1, 0] } else { &[245, 255] });
                            xf[6] = 32;
                            xf[9] = if i == 16 { 248 } else { 244 };
                            xf[18] = 192;
                            xf[19] = 32;
                            push(&mut out, 224, &xf)
                        }
                        push(&mut out, 659, &[0, 128, 0, 255]);
                    }
                }
                133 => {
                    offsets.push(out.len() as u64 + 4);
                    push(&mut out, 133, v)
                }
                6 | 515 => {
                    ensure!(
                        if id == 6 {
                            numeric_formula(v)
                        } else {
                            v.len() == 14
                        },
                        "invalid cell record"
                    );
                    let mut cell = v.to_vec();
                    cell[4..6].copy_from_slice(&16u16.to_le_bytes());
                    cells.push((word(v), word(&v[2..]), id, cell));
                }
                10 => {
                    if sheet > 0 {
                        let sort = cells.len() >= 65536;
                        if sort {
                            emit(s, "sort", "Workbook", 0, 1, "sheets");
                        }
                        cells.sort_unstable_by_key(|x| (x.0, x.1));
                        if sort {
                            emit(s, "sort", "Workbook", 1, 1, "sheets");
                        }
                        ensure!(
                            !cells
                                .windows(2)
                                .any(|w| w[0].0 == w[1].0 && w[0].1 == w[1].1),
                            "duplicate cells"
                        );
                        let mut dim = [0; 14];
                        dim[4..8].copy_from_slice(
                            &(cells.last().context("empty sheet")?.0 as u32 + 1).to_le_bytes(),
                        );
                        let col = cells.iter().map(|x| x.1).max().unwrap();
                        ensure!(col < 256, "invalid BIFF column");
                        dim[10..12].copy_from_slice(&(col + 1).to_le_bytes());
                        push(&mut out, 512, &dim);
                        for (_, _, id, v) in cells.drain(..) {
                            push(&mut out, id, &v);
                        }
                        let mut view = [0; 18];
                        view[0] = 182;
                        view[1] = if sheet == 1 { 2 } else { 0 };
                        view[6] = 64;
                        push(&mut out, 574, &view);
                        emit(
                            s,
                            "rebuild",
                            "Workbook",
                            sheet as u64,
                            offsets.len() as u64,
                            "sheets",
                        )
                    }
                    push(&mut out, 10, &[]);
                    #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
                    if sheet > 0 {
                        web_step!(SheetWrite);
                    }
                    for (i, chunk) in out.chunks(1 << 20).enumerate() {
                        output.write_all(chunk)?;
                        if out.len() > 1 << 20 {
                            emit(
                                s,
                                "sheet-write",
                                &format!("Workbook/{sheet}"),
                                ((i << 20) + chunk.len()) as u64,
                                out.len() as u64,
                                "bytes",
                            );
                        }
                    }
                    out.clear();
                    #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
                    if sheet > 0 {
                        web_step!(BiffRebuild);
                    }
                    sheet += 1;
                }
                _ => {}
            }
            Ok(())
        })
    })?;
    Ok(())
}
impl Book {
    pub fn write(
        self,
        input: &mut File,
        f: &mut (impl Read + Write + Seek),
        p: &Plan,
        s: &Sink,
    ) -> Result<()> {
        let (len, patches, views) = match self {
            Book::Patch {
                len,
                patches,
                views,
            } => (len, patches, views),
            Book::Rebuild => {
                ensure!(
                    p.has(rules::REBUILD_BIFF, "Workbook"),
                    "missing BIFF rebuild action"
                );
                let mut ole = cfb::CompoundFile::create(f)?;
                let mut stream = ole.create_stream("Workbook")?;
                rebuild(input, &mut stream, s)?;
                stream.flush()?;
                return Ok(());
            }
        };
        web_step!(Copy);
        progress::copy(input, f, input.size()?, "input", s)?;
        f.rewind()?;
        let mut ole = cfb::CompoundFile::open(f)?;
        let mut stream = ole.open_stream("Workbook")?;
        if p.has(rules::SST_RUNS, "Workbook/SST") {
            web_step!(Patch);
            let count = patches.len();
            for (i, (j, start, font)) in patches.into_iter().enumerate() {
                stream.seek(std::io::SeekFrom::Start(j))?;
                stream.write_all(&start.to_le_bytes())?;
                stream.write_all(&font.to_le_bytes())?;
                if (i + 1) % 512 == 0 || i + 1 == count {
                    emit(
                        s,
                        "patch",
                        "Workbook/SST",
                        (i + 1) as u64,
                        count as u64,
                        "runs",
                    );
                }
            }
        }
        views::write(&mut stream, &views, p, s)?;
        stream.flush()?;
        emit(s, "write", "Workbook", len, len, "bytes");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arithmetic_requires_a_complete_self_contained_stack() {
        let cell = |tokens: &[u8]| {
            let mut data = vec![0; 20];
            data.extend((tokens.len() as u16).to_le_bytes());
            data.extend(tokens);
            data
        };
        let mut tokens = vec![0x1f];
        tokens.extend(1.5f64.to_le_bytes());
        tokens.extend([0x1e, 2, 0, 0x05, 0x13, 0x15]);
        assert!(numeric_formula(&cell(&tokens)));
        for bad in [
            &[0x1e, 1, 0, 3][..],
            &[0x1e, 1, 0, 0x1e, 2, 0],
            &[0x1e, 1],
            &[0x23, 1, 0, 0, 0],
            &[1, 0, 0, 0, 0],
            &[0x3a, 0, 0, 0, 0, 0, 0],
        ] {
            assert!(!numeric_formula(&cell(bad)));
        }
        for index in [14, 20] {
            let mut data = cell(&tokens);
            data[index] ^= 8;
            assert!(!numeric_formula(&data));
        }
    }

    #[test]
    fn continued_sst_uses_absolute_patch_offsets() -> Result<()> {
        let mut data = Vec::new();
        // One string, two equal-font runs. Its second character is wide.
        push(
            &mut data,
            252,
            &[1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 8, 2, 0, b'A'],
        );
        push(&mut data, 60, &[1, b'B', 0, 0, 0, 3, 0, 0, 0, 3, 0]);
        let size = data.len() as u64;
        let mut raw = data.as_slice();
        let mut c = Cursor {
            reader: std::io::BufReader::with_capacity(3, &mut raw),
            data: vec![],
            at: 0,
            end: 0,
            size,
            s: &|_| {},
            stage: "biff",
        };
        assert_eq!(c.record()?, 252);
        assert_eq!(rich(&mut c, &|_| {})?, [(size - 8, 0, 3), (size - 4, 1, 3)]);
        assert!(c.record().is_err());
        Ok(())
    }
}
