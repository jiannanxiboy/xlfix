use super::*;
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

const WAIT_INTERVAL: Duration = Duration::from_millis(25);

// sync_all exposes no byte count. Keep callbacks on the calling thread and
// wait for the actual result (including errors) before allowing publication.
pub(super) fn sync(
    object: &str,
    s: &Sink,
    flush: impl Fn() -> io::Result<()> + Sync,
) -> Result<()> {
    emit(s, "sync", object, 0, 1, "files");
    std::thread::scope(|scope| -> Result<()> {
        let start = Instant::now();
        let (tx, rx) = mpsc::channel();
        let run = &flush;
        let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
            let result = run();
            let _ = tx.send(());
            result
        });
        let Ok(worker) = worker else {
            // A thread limit must not prevent or skip the durability barrier.
            return Ok(flush()?);
        };
        while let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(WAIT_INTERVAL) {
            s(&Event {
                stage: "sync",
                object,
                completed: 0,
                total: 1,
                unit: "files",
                wait_ms: Some(start.elapsed().as_millis() as u64),
            });
        }
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("sync worker panicked"))??;
        Ok(())
    })?;
    emit(s, "sync", object, 1, 1, "files");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn sync_waits_on_caller_and_never_claims_partial_completion() {
        for fail in [false, true] {
            let caller = std::thread::current().id();
            let pulses = AtomicUsize::new(0);
            let events = RefCell::new(Vec::new());
            let result = sync(
                "output",
                &|e| {
                    assert_eq!(std::thread::current().id(), caller);
                    assert_eq!(
                        (e.stage, e.object, e.unit, e.total),
                        ("sync", "output", "files", 1)
                    );
                    if e.wait_ms.is_some() {
                        assert_eq!(e.completed, 0);
                        pulses.fetch_add(1, Ordering::Relaxed);
                    } else {
                        assert!(serde_json::to_value(e).unwrap().get("wait_ms").is_none());
                    }
                    events.borrow_mut().push((e.completed, e.wait_ms));
                },
                || {
                    let start = Instant::now();
                    while pulses.load(Ordering::Relaxed) < 2 {
                        assert!(start.elapsed() < Duration::from_secs(5));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    if fail {
                        Err(io::Error::other("sync failed"))
                    } else {
                        Ok(())
                    }
                },
            );
            let mut events = events.into_inner();
            assert_eq!(events.remove(0), (0, None));
            if fail {
                assert_eq!(result.unwrap_err().to_string(), "sync failed");
            } else {
                result.unwrap();
                assert_eq!(events.pop(), Some((1, None)));
            }
            assert!(events.len() >= 2);
            let mut last = 0;
            for (completed, wait) in events {
                assert_eq!(completed, 0);
                assert!(wait.unwrap() > last);
                last = wait.unwrap();
            }
        }
    }
}
