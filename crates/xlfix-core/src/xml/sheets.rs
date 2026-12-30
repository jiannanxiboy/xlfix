use super::*;
use anyhow::Context;
use std::sync::mpsc::sync_channel;

#[cfg(test)]
mod dense;

const BLOCK: usize = 4 << 20;

fn read_blocks(
    r: &mut dyn Read,
    size: u64,
    mut visit: impl FnMut(&mut Vec<u8>, usize, u64) -> Result<()>,
) -> Result<Vec<u8>> {
    let mut buf = vec![0; BLOCK];
    let mut carry = Vec::new();
    let mut pos = 0;
    while pos < size {
        let offset = carry.len();
        buf[..offset].copy_from_slice(&carry);
        let n = (BLOCK - offset).min((size - pos) as usize);
        ensure!(n != 0, "short worksheet");
        let len = offset + n;
        r.read_exact(&mut buf[offset..len])?;
        pos += n as u64;
        let end = memchr::memrchr(b'>', &buf[..len])
            .map(|i| i + 1)
            .or_else(|| blocks::text_break(&buf[..len]))
            .context("oversize worksheet fragment")?;
        carry.clear();
        carry.extend_from_slice(&buf[end..len]);
        visit(&mut buf, end, pos)?;
    }
    ensure!(r.read(&mut [0])? == 0, "worksheet size mismatch");
    Ok(carry)
}

// Two circulating buffers, one inflater. Only the caller touches the sink,
// the reference indexes, the shared cache budget or the output archive.
fn pipeline(
    r: &mut (dyn Read + Send),
    size: u64,
    mut consume: impl FnMut(&[u8], u64) -> Result<()>,
) -> Result<Vec<u8>> {
    let result = std::thread::scope(|scope| -> Result<Option<Vec<u8>>> {
        let (ready, blocks) = sync_channel(0);
        let (recycle, free) = sync_channel(1);
        let reader = &mut *r;
        let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
            read_blocks(reader, size, |buf, end, pos| {
                let next = free.recv()?;
                let full = std::mem::replace(buf, next);
                ready
                    .send((full, end, pos))
                    .map_err(|_| anyhow::anyhow!("scan cancelled"))
            })
        });
        let Ok(worker) = worker else {
            return Ok(None);
        };
        // On a read failure the receiver can disappear before the first
        // handoff. Always return the reader's error from join in that case.
        let _ = recycle.send(vec![0; BLOCK]);
        for (buf, end, pos) in blocks {
            consume(&buf[..end], pos)?;
            // The reader may have already reached EOF.
            let _ = recycle.send(buf);
        }
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("worksheet reader panicked"))?
            .map(Some)
    })?;
    match result {
        Some(carry) => Ok(carry),
        None => read_blocks(r, size, |buf, end, pos| consume(&buf[..end], pos)),
    }
}

// Reference analysis must never depend on which blank-style actions
// are enabled. Feed the original XML to both reference consumers.
pub(super) fn references(
    workers: usize,
    r: &mut (dyn Read + Send),
    size: u64,
    name: &str,
    s: &Sink,
    mut visit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut consume = |bytes: &[u8], pos: u64| {
        visit(bytes)?;
        emit(s, "scan", name, pos, size, "bytes");
        Ok(())
    };
    let carry = if workers > 1 {
        pipeline(r, size, consume)?
    } else {
        read_blocks(r, size, |buf, end, pos| consume(&buf[..end], pos))?
    };
    visit(&carry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipeline_propagates_reader_and_consumer_failures() {
        let mut bytes = &b"<x/>extra"[..];
        let err = pipeline(&mut bytes, 4, |_, _| Ok(())).unwrap_err();
        assert!(err.to_string().contains("worksheet size mismatch"));
        let mut short = &b"<x/>"[..];
        assert!(pipeline(&mut short, 5, |_, _| Ok(())).is_err());
        // The producer may already be waiting for its second buffer.
        let bytes = vec![b'>'; 3 * BLOCK];
        let err = pipeline(&mut bytes.as_slice(), bytes.len() as u64, |_, _| {
            anyhow::bail!("consumer stopped")
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "consumer stopped");
    }
}
