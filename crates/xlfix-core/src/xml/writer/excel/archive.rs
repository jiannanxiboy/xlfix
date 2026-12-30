//! Emit the Office ZIP headers. Part sizes are known up front so no data
//! descriptors are needed. Only the central directory is retained in memory.
use anyhow::{Result, ensure};
use std::io::{self, Read, Write};

const MAX: u64 = u32::MAX as u64;

pub(super) struct Entry<'a> {
    pub name: &'a str,
    pub stored: bool,
    pub crc: u32,
    pub size: u64,
    pub compressed: u64,
}

fn padding(name: &str) -> usize {
    match name {
        "[Content_Types].xml" | "_rels/.rels" => 512,
        "xl/_rels/workbook.xml.rels" => 256,
        _ if name.starts_with("docProps/") || name.starts_with("customXml/_rels/") => 256,
        _ if name.starts_with("customXml/") => 32,
        _ => 0,
    }
}

fn short(n: u64) -> [u8; 4] {
    (n.min(MAX) as u32).to_le_bytes()
}

impl Entry<'_> {
    fn header(&self, central: bool, offset: u64, dst: &mut Vec<u8>) -> Result<()> {
        let name_len = u16::try_from(self.name.len())?;
        let mut extra = Vec::new();
        let mut fields = vec![];
        for v in [self.size, self.compressed, if central { offset } else { 0 }] {
            if v >= MAX {
                fields.extend(v.to_le_bytes());
            }
        }
        let version: u16 = if !fields.is_empty() {
            extra.extend(1u16.to_le_bytes());
            extra.extend((fields.len() as u16).to_le_bytes());
            extra.extend(fields);
            45
        } else if self.stored {
            10
        } else {
            20
        };
        let reserved = padding(self.name);
        if !central && reserved != 0 {
            // OPC growth hint, present only in the local file header.
            extra.extend(0xa220u16.to_le_bytes());
            extra.extend(((reserved + 4) as u16).to_le_bytes());
            extra.extend(0xa028u16.to_le_bytes());
            extra.extend((reserved as u16).to_le_bytes());
            extra.resize(extra.len() + reserved, 0);
        }
        if central {
            dst.extend(b"PK\x01\x02");
            dst.extend(45u16.to_le_bytes());
        } else {
            dst.extend(b"PK\x03\x04");
        }
        let method: u16 = if self.stored { 0 } else { 8 };
        let flags: u16 =
            (if self.stored { 0 } else { 6 }) | if self.name.is_ascii() { 0 } else { 1 << 11 };
        dst.extend(version.to_le_bytes());
        dst.extend(flags.to_le_bytes());
        dst.extend(method.to_le_bytes());
        dst.extend([0, 0, 0x21, 0]); // DOS epoch
        dst.extend(self.crc.to_le_bytes());
        dst.extend(short(self.compressed));
        dst.extend(short(self.size));
        dst.extend(name_len.to_le_bytes());
        dst.extend((extra.len() as u16).to_le_bytes());
        if central {
            dst.extend([0; 10]); // comment, disk number, file attributes
            dst.extend(short(offset));
        }
        dst.extend(self.name.as_bytes());
        dst.extend(extra);
        Ok(())
    }
}

pub(super) struct Archive<W> {
    out: W,
    offset: u64,
    count: u64,
    directory: Vec<u8>,
}

impl<W: Write> Archive<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            offset: 0,
            count: 0,
            directory: Vec::new(),
        }
    }

    pub fn push(&mut self, entry: Entry<'_>, mut data: impl Read) -> Result<()> {
        let mut header = Vec::new();
        entry.header(false, self.offset, &mut header)?;
        entry.header(true, self.offset, &mut self.directory)?;
        self.out.write_all(&header)?;
        let n = io::copy(&mut data, &mut self.out)?;
        ensure!(
            n == entry.compressed,
            "incomplete ZIP member {}",
            entry.name
        );
        self.offset += header.len() as u64 + n;
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.out.write_all(&self.directory)?;
        let len = self.directory.len() as u64;
        if self.count >= u16::MAX as u64 || self.offset >= MAX || len >= MAX {
            self.out.write_all(b"PK\x06\x06")?;
            self.out.write_all(&44u64.to_le_bytes())?;
            self.out.write_all(&[45, 0, 45, 0])?;
            self.out.write_all(&[0; 8])?;
            for n in [self.count, self.count, len, self.offset] {
                self.out.write_all(&n.to_le_bytes())?;
            }
            self.out.write_all(b"PK\x06\x07")?;
            self.out.write_all(&0u32.to_le_bytes())?;
            self.out.write_all(&(self.offset + len).to_le_bytes())?;
            self.out.write_all(&1u32.to_le_bytes())?;
        }
        self.out.write_all(b"PK\x05\x06")?;
        self.out.write_all(&[0; 4])?;
        let count = (self.count.min(u16::MAX as u64) as u16).to_le_bytes();
        self.out.write_all(&count)?;
        self.out.write_all(&count)?;
        self.out.write_all(&short(len))?;
        self.out.write_all(&short(self.offset))?;
        self.out.write_all(&[0; 2])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn zip64_size_and_offset_fields_are_independent() -> Result<()> {
        let entry = Entry {
            name: "x",
            stored: false,
            crc: 0,
            size: MAX + 123,
            compressed: 10,
        };
        let mut header = vec![];
        entry.header(true, MAX + 456, &mut header)?;
        assert_eq!(&header[20..24], &10u32.to_le_bytes());
        assert_eq!(&header[24..28], &u32::MAX.to_le_bytes());
        assert_eq!(&header[42..46], &u32::MAX.to_le_bytes());
        assert_eq!(&header[47..51], &[1, 0, 16, 0]);
        assert_eq!(&header[51..59], &(MAX + 123).to_le_bytes());
        assert_eq!(&header[59..], &(MAX + 456).to_le_bytes());
        let mut bytes = vec![];
        let mut archive = Archive::new(&mut bytes);
        archive.push(entry, Cursor::new([0; 10]))?;
        archive.finish()?;
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let item = zip.by_index_raw(0)?;
        assert_eq!(item.size(), MAX + 123);
        assert_eq!(item.compressed_size(), 10);
        Ok(())
    }
}
