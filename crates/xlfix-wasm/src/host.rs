//! Synchronous, worker-local handles. No paths are passed to the browser.
use anyhow::{Result, ensure};
use std::io::{self, Read, Seek, SeekFrom, Write};
use xlfix_core::{
    Sink, emit,
    platform::{Compression, Input, Platform, Runtime},
};

#[link(wasm_import_module = "lab")]
unsafe extern "C" {
    fn scratch_new() -> u32;
    fn release(id: u32);
    fn length(id: u32) -> u32;
    fn read_at(id: u32, pos: u32, buf: *mut u8, len: usize) -> i32;
    fn write_at(id: u32, pos: u32, buf: *const u8, len: usize) -> i32;
    fn truncate(id: u32);
    fn publish();
}

pub struct File {
    id: u32, // 0: immutable source, 1: staged output, 2+: scratch
    pos: u64,
}

pub struct Source(pub Compression, pub File);
impl Source {
    pub fn new(compression: Compression) -> Self {
        Self(compression, File { id: 0, pos: 0 })
    }
}
impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1.read(buf)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.1.seek(from)
    }
}
impl Input for Source {
    fn size(&self) -> io::Result<u64> {
        Ok(unsafe { length(0) } as u64)
    }
    fn try_clone(&self) -> io::Result<Box<dyn Input>> {
        Ok(Box::new(Self(
            self.0,
            File {
                id: 0,
                pos: self.1.pos,
            },
        )))
    }
    fn runtime(&self) -> Runtime {
        Runtime {
            workers: 1,
            spool: |_| {
                Box::new(File {
                    id: unsafe { scratch_new() },
                    pos: 0,
                })
            },
            compression: self.0,
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        if self.id > 1 {
            unsafe { release(self.id) };
        }
    }
}

impl Seek for File {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => (unsafe { length(self.id) } as u64).checked_add_signed(n),
        }
        .filter(|&n| n <= u32::MAX as u64)
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

impl Read for File {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // The host copies synchronously and never retains the borrowed memory.
        let n = unsafe { read_at(self.id, self.pos as u32, buf.as_mut_ptr(), buf.len()) };
        if n < 0 || n as usize > buf.len() {
            return Err(io::Error::other("input read failed"));
        }
        self.pos += n as u64;
        Ok(n as usize)
    }
}

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.id == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let n = unsafe { write_at(self.id, self.pos as u32, buf.as_ptr(), buf.len()) };
        if n < 0 || n as usize > buf.len() {
            return Err(io::Error::other("scratch capacity exceeded"));
        }
        self.pos += n as u64;
        Ok(n as usize)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Browser;
impl Platform for Browser {
    type Destination = ();
    type Stage = File;
    fn check(_: &(), format: &str) -> Result<String> {
        ensure!(unsafe { length(1) } == 0, "output exists");
        Ok(format!("result.{format}"))
    }
    fn stage(_: &()) -> Result<File> {
        Ok(File { id: 1, pos: 0 })
    }
    fn truncate(stage: &mut File) -> Result<()> {
        unsafe { truncate(stage.id) };
        Ok(())
    }
    fn publish(_: File, _: &(), object: &str, s: &Sink) -> Result<()> {
        emit(s, "publish", object, 0, 1, "files");
        unsafe { publish() };
        emit(s, "publish", object, 1, 1, "files");
        Ok(())
    }
}
