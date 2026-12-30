//! At most two large worksheets in flight. Only the calling thread invokes
//! the progress sink. Results are always returned in input order.
use super::*;
use std::{sync::mpsc, thread};

pub(super) fn run<T: Sync, R: Send>(
    workers: usize,
    z: &mut Archive,
    batch: &[T],
    sink: &Sink,
    size: impl Fn(&T) -> u64,
    work: impl Fn(&mut Archive, &T, &Sink) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let serial = |z: &mut Archive| batch.iter().map(|t| work(z, t, sink)).collect();
    let [a, b] = batch else { return serial(z) };
    if size(a).min(size(b)) < LARGE || workers < 2 {
        return serial(z);
    }
    thread::scope(|scope| {
        let mut reader = z.clone();
        let (tx, rx) = mpsc::sync_channel(16);
        let task = &work;
        let child = thread::Builder::new().spawn_scoped(scope, move || {
            task(&mut reader, b, &|e| {
                let _ = tx.send((
                    e.stage.to_owned(),
                    e.object.to_owned(),
                    e.completed,
                    e.total,
                ));
            })
        });
        let Ok(child) = child else { return serial(z) };
        let report = |(stage, name, done, total): (String, String, u64, u64)| {
            emit(sink, &stage, &name, done, total, "bytes");
        };
        let left = work(z, a, &|e| {
            rx.try_iter().for_each(report);
            sink(e);
        });
        rx.into_iter().for_each(report);
        let right = child
            .join()
            .map_err(|_| anyhow::anyhow!("worksheet worker panicked"))?;
        Ok(vec![left?, right?])
    })
}
