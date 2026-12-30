//! Forward unmodified inflater blocks to the column validator while the
//! original consumer (tail) keeps its own buffer and progress callbacks.
use anyhow::{Result, ensure};
use std::io::{self, BufRead, Cursor, Read};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

pub type Companion<'a> = dyn FnMut(&mut (dyn Read + Send), u64) -> Result<()> + 'a;

struct Tee<R> {
    source: R,
    send: Option<SyncSender<Vec<u8>>>,
    left: u64,
    eof: bool,
}

impl<R: Read> Read for Tee<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "worksheet too long"))?;
        if n == 0 {
            self.eof |= !buf.is_empty();
        } else if let Some(tx) = &self.send
            && tx.send(buf[..n].to_vec()).is_err()
        {
            // The validator may reject the XML early. Finish tail normally.
            self.send = None;
        }
        Ok(n)
    }
}

struct Blocks {
    recv: Receiver<Vec<u8>>,
    block: Cursor<Vec<u8>>,
}
impl BufRead for Blocks {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.block.fill_buf()?.is_empty()
            && let Ok(next) = self.recv.recv()
        {
            self.block = Cursor::new(next);
        }
        self.block.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        self.block.consume(n);
    }
}
impl Read for Blocks {
    fn read(&mut self, mut buf: &mut [u8]) -> io::Result<usize> {
        let n = io::Write::write(&mut buf, self.fill_buf()?)?;
        self.consume(n);
        Ok(n)
    }
}

pub fn paired<T: Send>(
    source: impl Read + Send,
    size: u64,
    other: &mut Companion<'_>,
    validate: impl FnOnce(&mut dyn BufRead) -> Result<T> + Send,
) -> Result<T> {
    std::thread::scope(|scope| {
        let (tx, recv) = sync_channel(1);
        let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
            let mut stream = Blocks {
                recv,
                block: Cursor::default(),
            };
            validate(&mut stream)
        })?;
        let mut tee = Tee {
            source,
            send: Some(tx),
            left: size,
            eof: false,
        };
        let result = other(&mut tee, size);
        drop(tee.send);
        let columns = worker
            .join()
            .map_err(|_| anyhow::anyhow!("column validator panicked"))?;
        result?;
        ensure!(tee.left == 0 && tee.eof, "incomplete shared scan");
        columns
    })
}
