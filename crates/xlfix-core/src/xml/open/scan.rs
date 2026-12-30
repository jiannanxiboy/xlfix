//! A repair-only scan can overlap independent members with workbook analysis.
//! Only byte probes run in parallel. XML confirmation, actions and the
//! caller's progress sink stay on the calling thread.
use super::*;
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

type Patches = HashMap<String, Patch>;

struct Sheet {
    index: usize,
    name: String,
    size: u64,
}

fn sheets(z: &mut Archive, clean: &HashSet<String>) -> Result<Vec<Sheet>> {
    let mut sheets: Vec<_> = z
        .file_names()
        .filter(|name| {
            name.starts_with("xl/worksheets/") && name.ends_with(".xml") && !clean.contains(*name)
        })
        .map(|name| Sheet {
            index: z.index_for_name(name).unwrap(),
            name: name.to_owned(),
            size: 0,
        })
        .collect();
    for sheet in &mut sheets {
        sheet.size = z.by_index_raw(sheet.index)?.size();
    }
    sheets.sort_by_key(|sheet| std::cmp::Reverse(sheet.size));
    Ok(sheets)
}

impl Sheet {
    fn check(&self, z: &mut Archive, buf: &mut Vec<u8>, progress: impl FnMut(u64)) -> Result<bool> {
        buf.resize(self.size.min(BLOCK as u64) as usize, 0);
        if self.size >= BLOCK as u64 {
            let file = z.by_index_raw(self.index)?;
            if file.compression() == zip::CompressionMethod::Deflated && !file.encrypted() {
                // ZIP's small input buffer yields thousands of short reads on
                // dense sheets. Keep the same inflater, with a larger window
                // of compressed input, and verify the original member CRC.
                let crc = file.crc32();
                let mut input =
                    flate2::bufread::DeflateDecoder::new(BufReader::with_capacity(256 << 10, file));
                return probe(&mut input, buf, self.size, Some(crc), progress);
            }
        }
        probe(&mut z.by_index(self.index)?, buf, self.size, None, progress)
    }
    fn confirm(&self, z: &mut Archive, s: &Sink, patches: &mut Patches) -> Result<()> {
        web_step!(OpenXml);
        let patch = parse(
            BufReader::new(z.by_index(self.index)?),
            self.size,
            &self.name,
            s,
        )?;
        if !patch.formulas.is_empty() || !patch.copies.is_empty() {
            patches.insert(self.name.clone(), patch);
        }
        Ok(())
    }
}

// Returning false always requests a complete XML pass on the original part.
fn probe(
    input: &mut impl Read,
    buf: &mut [u8],
    size: u64,
    crc: Option<u32>,
    mut progress: impl FnMut(u64),
) -> Result<bool> {
    let mut probe = Probe::default();
    let mut hash = crc32fast::Hasher::new();
    let mut reported = 0;
    while probe.bytes < size {
        let n = input.read(buf)?;
        ensure!(
            n != 0 && n as u64 <= size - probe.bytes,
            "worksheet size mismatch"
        );
        probe.observe(&buf[..n]);
        if size > BLOCK as u64 && (probe.bytes - reported >= BLOCK as u64 || probe.bytes == size) {
            progress(probe.bytes);
            reported = probe.bytes;
        }
        if probe.possible {
            return Ok(false);
        }
        if crc.is_some() {
            hash.update(&buf[..n]);
        }
    }
    ensure!(input.read(&mut [0])? == 0, "worksheet size mismatch");
    if let Some(expected) = crc {
        ensure!(hash.finalize() == expected, "invalid worksheet CRC");
    }
    Ok(probe.clean(size))
}

pub(in crate::xml) fn run<T>(
    workers: usize,
    z: &mut Archive,
    clean: &HashSet<String>,
    s: &Sink,
    metadata: impl FnOnce() -> Result<T>,
) -> Result<(T, Patches)> {
    let jobs = sheets(z, clean)?;
    let workers = workers
        .saturating_sub(1)
        .min(4)
        .min(jobs.iter().take_while(|j| j.size >= BLOCK as u64).count());
    if workers == 0 {
        let value = metadata()?;
        return Ok((value, sequential(z, &jobs, s)?));
    }
    let next = AtomicUsize::new(0);
    let mut pending = Vec::new();
    let (value, started) = thread::scope(|scope| -> Result<_> {
        let (tx, rx) = mpsc::sync_channel(128);
        let mut handles = Vec::new();
        for _ in 0..workers {
            let (mut reader, tx, next, jobs) = (z.clone(), tx.clone(), &next, &jobs);
            let worker =
                thread::Builder::new().spawn_scoped(scope, move || -> Result<Vec<usize>> {
                    let mut buf = Vec::new();
                    let mut hits = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(sheet) = jobs.get(i) else { break };
                        if !sheet.check(&mut reader, &mut buf, |pos| {
                            let _ = tx.send((i, pos));
                        })? {
                            hits.push(i);
                        }
                    }
                    Ok(hits)
                });
            if let Ok(handle) = worker {
                handles.push(handle);
            }
        }
        drop(tx);
        let started = !handles.is_empty();
        // Drain even on metadata errors so senders can always finish.
        let value = metadata();
        for (i, pos) in rx {
            let sheet = &jobs[i];
            emit(s, "open-scan", &sheet.name, pos, sheet.size, "bytes");
        }
        for handle in handles {
            pending.extend(
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("worksheet probe panicked"))??,
            );
        }
        Ok((value?, started))
    })?;
    if !started {
        return Ok((value, sequential(z, &jobs, s)?));
    }
    let mut patches = HashMap::new();
    pending.sort_unstable();
    for i in pending {
        jobs[i].confirm(z, s, &mut patches)?;
    }
    Ok((value, patches))
}

fn sequential(z: &mut Archive, jobs: &[Sheet], s: &Sink) -> Result<Patches> {
    let mut patches = HashMap::new();
    let mut buf = Vec::new();
    for sheet in jobs {
        web_step!(OpenScan);
        if !sheet.check(z, &mut buf, |pos| {
            emit(s, "open-scan", &sheet.name, pos, sheet.size, "bytes")
        })? {
            sheet.confirm(z, s, &mut patches)?;
        }
    }
    Ok(patches)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_requires_exact_length_and_crc() -> Result<()> {
        let data = b"<worksheet><f>A1=1</f><pageSetup copies='1'/></worksheet>";
        let size = data.len() as u64;
        let crc = crc32fast::hash(data);
        let scan = |len, crc| probe(&mut data.as_slice(), &mut [0; 64], len, Some(crc), |_| {});
        assert!(scan(size, crc)?);
        assert!(scan(size - 1, crc).is_err());
        assert!(scan(size + 1, crc).is_err());
        assert!(scan(size, crc ^ 1).is_err());
        Ok(())
    }
}
