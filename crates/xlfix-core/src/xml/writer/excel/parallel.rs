//! Compress independent, unchanged XML parts ahead of the ordered writer.
//! Bounded to 64 spools and four workers within the current workbook.
use super::*;
use crate::xml::shared;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

pub(super) fn prepare(
    input: &mut File,
    archive: &mut ZipArchive<impl Read + Seek>,
    plan: &Plan,
    sink: &Sink,
) -> Result<HashMap<usize, Encoded>> {
    let runtime = input.runtime();
    let workers = runtime.workers.min(4);
    let mut ready = HashMap::new();
    if workers < 2 || archive.len() < 2 {
        return Ok(ready);
    }
    let mut jobs = Vec::new();
    let mut bytes = 0;
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index)?;
        let name = file.name();
        let size = file.size();
        if !(64 << 10..=96 << 20).contains(&size)
            || bytes + size > 128 << 20
            || !name.ends_with(".xml")
            || name.starts_with("customUI/")
            || modified(plan, name)
            || !matches!(
                file.compression(),
                CompressionMethod::Deflated | CompressionMethod::Stored
            )
            || (file.compression() == CompressionMethod::Deflated
                && extra_flush(
                    input,
                    file.header_start(),
                    file.data_start(),
                    file.compressed_size(),
                )?)
        {
            continue;
        }
        jobs.push((size, index));
        bytes += size;
        if jobs.len() == 64 {
            break;
        }
    }
    if jobs.len() < 2 || bytes < 2 << 20 {
        return Ok(ready);
    }
    jobs.sort_unstable_by_key(|job| std::cmp::Reverse(job.0));
    let next = AtomicUsize::new(0);
    // Do not use the writer's ZIP reader during this scope. Its cloned
    // file shares the physical position; restore it before writing.
    let saved = input.stream_position()?;
    let reader = shared::open(input)?;
    thread::scope(|scope| -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(16);
        let mut handles = Vec::new();
        for _ in 0..workers.min(jobs.len()) {
            let (mut z, tx, jobs, next) = (reader.clone(), tx.clone(), &jobs, &next);
            let worker = thread::Builder::new().spawn_scoped(scope, move || -> Result<Vec<_>> {
                let mut parts = Vec::new();
                while let Some(&(size, index)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut src = z.by_index(index)?;
                    let name = src.name().to_owned();
                    // Bound retained compressed data to 16 MiB across all jobs.
                    let mut member = Member::with_limit(false, 256 << 10, runtime)?;
                    progress::copy(&mut src, &mut member, size, &name, &|e| {
                        let _ = tx.send((name.clone(), e.completed, size));
                    })?;
                    parts.push((index, member.finish()?));
                }
                Ok(parts)
            });
            // If no worker starts the ordinary writer handles every entry.
            if let Ok(handle) = worker {
                handles.push(handle);
            }
        }
        drop(tx);
        for (name, done, size) in rx {
            emit(sink, "compress", &name, done, size, "bytes");
        }
        for h in handles {
            ready.extend(
                h.join()
                    .map_err(|_| anyhow::anyhow!("compression worker panicked"))??,
            );
        }
        Ok(())
    })?;
    drop(reader);
    input.seek(SeekFrom::Start(saved))?;
    Ok(ready)
}
