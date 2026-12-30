//! Offline Excel compression with a bounded spool for each newly compressed member.
mod archive;
mod codec;
mod deflate;
use crate::platform::{Runtime, Scratch};
mod parallel;

use super::{
    Book, File, Plan, Range, Result, Seek, Sink, Write, ZipArchive, emit, modified, progress,
};
use archive::{Archive, Entry};
use codec::Deflater;
use std::io::{self, Read, SeekFrom};
use zip::CompressionMethod;

pub(super) struct Member {
    bytes: Box<dyn Scratch>,
    encoder: Option<Deflater>,
    crc: crc32fast::Hasher,
    size: u64,
}

impl Member {
    pub(super) fn new(stored: bool, runtime: Runtime) -> Result<Self> {
        Self::with_limit(stored, 2 << 20, runtime)
    }

    fn with_limit(stored: bool, limit: usize, runtime: Runtime) -> Result<Self> {
        Ok(Self {
            bytes: (runtime.spool)(limit),
            encoder: if stored {
                None
            } else {
                Some(Deflater::new(runtime.compression)?)
            },
            crc: crc32fast::Hasher::new(),
            size: 0,
        })
    }

    pub(super) fn finish(mut self) -> Result<Encoded> {
        let stored = self.encoder.is_none();
        if let Some(encoder) = self.encoder {
            encoder.finish(&mut self.bytes)?;
        }
        Ok(Encoded {
            bytes: self.bytes,
            stored,
            crc: self.crc.finalize(),
            size: self.size,
        })
    }
}

// A prepared worksheet keeps only the final stream and metadata, never a
// live zlib context. Streaming and cached writes use the same encoder.
pub(in crate::xml) struct Encoded {
    bytes: Box<dyn Scratch>,
    stored: bool,
    crc: u32,
    size: u64,
}

impl Encoded {
    fn append(mut self, name: &str, out: &mut Archive<impl Write>) -> Result<()> {
        let compressed = self.bytes.stream_position()?;
        #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
        if compressed >= 1 << 20 {
            web_step!(Append);
        }
        self.bytes.rewind()?;
        out.push(
            Entry {
                name,
                stored: self.stored,
                crc: self.crc,
                size: self.size,
                compressed,
            },
            self.bytes,
        )
    }
}

impl Write for Member {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(encoder) = &mut self.encoder {
            encoder.push(buf, &mut self.bytes)?;
        } else {
            self.bytes.write_all(buf)?;
        }
        self.crc.update(buf);
        self.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.bytes.flush()
    }
}

// A standard end marker alone does not identify the compression profile.
// Preserve a pre-existing stream only when there is evidence of an extra
// flush boundary, which cannot be recovered from its uncompressed XML.
fn extra_flush(input: &mut File, start: u64, data: u64, compressed: u64) -> io::Result<bool> {
    if compressed < 10 {
        return Ok(false);
    }
    // The cloned File passed to ZipArchive shares its cursor with input.
    let saved = input.stream_position()?;
    input.seek(SeekFrom::Start(start + 6))?;
    let mut flags = [0; 2];
    input.read_exact(&mut flags)?;
    let mut end = [0; 6];
    let mut found = false;
    if flags[0] & 6 == 6 {
        let mut left = compressed - 6;
        input.seek(SeekFrom::Start(
            data.checked_add(left).ok_or(io::ErrorKind::InvalidData)?,
        ))?;
        input.read_exact(&mut end)?;
        if end == [0, 0, 255, 255, 3, 0] {
            input.seek(SeekFrom::Start(data))?;
            let mut buf = [0; 32768];
            let mut carry = 0;
            while left > 0 {
                let n = left.min((buf.len() - carry) as u64) as usize;
                input.read_exact(&mut buf[carry..carry + n])?;
                let len = carry + n;
                if memchr::memmem::find(&buf[..len], &[0, 0, 255, 255]).is_some() {
                    found = true;
                    break;
                }
                carry = len.min(3);
                buf.copy_within(len - carry..len, 0);
                left -= n as u64;
            }
        }
    }
    input.seek(SeekFrom::Start(saved))?;
    Ok(found)
}

pub(super) fn write(
    book: &mut Book,
    input: &mut File,
    out: &mut impl Write,
    plan: &Plan,
    edits: &[Range<usize>],
    s: &Sink,
) -> Result<()> {
    let runtime = input.runtime();
    let mut archive = Archive::new(out);
    let raw = progress::RawProgress::default();
    let mut file = input.try_clone()?;
    let mut z = ZipArchive::new(progress::Source {
        file: &mut file,
        raw: &raw,
        sink: s,
    })?;
    let total = z.len() as u64;
    if !z.is_empty() {
        emit(s, "write", z.by_index_raw(0)?.name(), 0, total, "parts");
    }
    let mut prepared = parallel::prepare(input, &mut z, plan, s)?;
    for i in 0..z.len() {
        let mut src = z.by_index(i)?;
        let name = src.name().to_owned();
        if i != 0 {
            emit(s, "write", &name, i as u64, total, "parts");
        }
        if let Some(encoded) = prepared.remove(&i) {
            encoded.append(&name, &mut archive)?;
            continue;
        }
        let change = modified(plan, &name);
        if plan.has(crate::rules::BLANK_STYLES, &name)
            && let Some(cached) = book
                .blanks
                .get_mut(&name)
                .and_then(|patch| patch.cached.take())
        {
            web_step!(Append);
            cached.append(&name, &mut archive)?;
            emit(s, "reuse-blanks", &name, 1, 1, "parts");
            continue;
        }
        let size = src.size();
        let compressed = src.compressed_size();
        let stored = src.compression() == CompressionMethod::Stored;
        // Excel carries opaque custom ribbon resources across saves.
        let opaque = name.starts_with("customUI/") && !name.ends_with(".rels");
        let image = name.starts_with("xl/media/")
            && matches!(
                name.rsplit('.')
                    .next()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("jpg" | "jpeg" | "png" | "gif")
            );
        if !change
            && ((stored && (image || opaque || src.is_dir()))
                || (src.compression() == CompressionMethod::Deflated
                    && (opaque
                        || extra_flush(input, src.header_start(), src.data_start(), compressed)?)))
        {
            let crc = src.crc32();
            drop(src);
            web_step!(Copy);
            raw.start(&name, compressed, s);
            archive.push(
                Entry {
                    name: &name,
                    stored,
                    crc,
                    size,
                    compressed,
                },
                z.by_index_raw(i)?,
            )?;
            raw.stop();
        } else {
            let mut member = Member::new(!change && (image || src.is_dir()), runtime)?;
            if change {
                book.write_modified(&mut src, &mut member, plan, edits, s)?;
            } else {
                #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
                if image || src.is_dir() {
                    web_step!(Copy);
                } else {
                    web_step!(Compress);
                }
                progress::copy(&mut src, &mut member, size, &name, s)?;
            }
            member.finish()?.append(&name, &mut archive)?;
        }
    }
    emit(s, "write", super::WB, total, total, "parts");
    emit(s, "seal", "zip", 0, 1, "archives");
    archive.finish()?;
    emit(s, "seal", "zip", 1, 1, "archives");
    Ok(())
}
