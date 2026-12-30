use super::*;
use std::cell::RefCell;
use std::io::{self, SeekFrom};
pub fn copy(
    r: &mut impl Read,
    out: &mut impl Write,
    size: u64,
    name: &str,
    s: &Sink,
) -> Result<()> {
    let mut buf = vec![0; size.min(1 << 20) as usize];
    let mut pos = 0;
    while pos < size {
        let n = (size - pos).min(buf.len() as u64) as usize;
        r.read_exact(&mut buf[..n])?;
        out.write_all(&buf[..n])?;
        pos += n as u64;
        emit(s, "copy", name, pos, size, "bytes");
    }
    ensure!(r.read(&mut [0])? == 0, "input grew during copy");
    Ok(())
}

// Measure raw ZIP member reads without decompressing the part or counting directory seeks.
#[derive(Default)]
pub struct RawProgress(RefCell<Option<(String, u64, u64)>>);
impl RawProgress {
    pub fn start(&self, name: &str, size: u64, s: &Sink) {
        if size > 2 << 20 {
            self.0.replace(Some((name.to_owned(), size, 0)));
            emit(s, "raw-copy", name, 0, size, "bytes");
        }
    }
    pub fn stop(&self) {
        self.0.take();
    }
}

pub struct Source<'a> {
    pub file: &'a mut File,
    pub raw: &'a RawProgress,
    pub sink: &'a Sink<'a>,
}
impl Seek for Source<'_> {
    fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
        self.file.seek(at)
    }
}
impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if let Some((name, size, pos)) = self.raw.0.borrow_mut().as_mut() {
            let prev = *pos;
            *pos += n as u64;
            if n != 0 && (*pos >> 21 != prev >> 21 || pos == size) {
                emit(self.sink, "raw-copy", name, *pos, *size, "bytes");
            }
        }
        Ok(n)
    }
}
