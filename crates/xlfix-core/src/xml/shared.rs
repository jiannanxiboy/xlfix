//! ZipArchive clones share their central directory. Give each clone its
//! own logical position on the *same* open file (File::try_clone shares
//! the physical position). Decompression and parsing happen outside the lock.
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Mutex},
};
use zip::ZipArchive;

pub(super) trait Reader: Read + Seek + Send {}
impl<T: Read + Seek + Send> Reader for T {}

pub(super) type Archive<'a> = ZipArchive<Cursor<'a>>;

#[derive(Clone)]
pub(super) struct Cursor<'a> {
    shared: Arc<Mutex<(&'a mut dyn Reader, u64)>>,
    at: u64,
}

pub(super) fn open(file: &mut dyn Reader) -> anyhow::Result<Archive<'_>> {
    let at = file.stream_position()?;
    Ok(ZipArchive::new(Cursor {
        shared: Arc::new(Mutex::new((file, at))),
        at,
    })?)
}

impl Read for Cursor<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut guard = self
            .shared
            .lock()
            .map_err(|_| io::Error::other("ZIP cursor poisoned"))?;
        let (file, physical) = &mut *guard;
        if *physical != self.at {
            *physical = file.seek(SeekFrom::Start(self.at))?;
        }
        let n = file.read(buf)?;
        self.at += n as u64;
        *physical = self.at;
        Ok(n)
    }
}

impl Seek for Cursor<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.at = match pos {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(n) => self
                .at
                .checked_add_signed(n)
                .ok_or(io::ErrorKind::InvalidInput)?,
            SeekFrom::End(n) => {
                let mut guard = self
                    .shared
                    .lock()
                    .map_err(|_| io::Error::other("ZIP cursor poisoned"))?;
                let (file, physical) = &mut *guard;
                *physical = file.seek(SeekFrom::End(n))?;
                *physical
            }
        };
        Ok(self.at)
    }
}
