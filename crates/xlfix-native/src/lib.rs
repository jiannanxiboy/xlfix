//! Native path API and transactional file publication.
mod sync;
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};
use tempfile::NamedTempFile;
pub use xlfix_core::{
    DeadNames, Diagnosis, Event, Execution, Finding, Goal, Options, Plan, Policy, Scan, Scope,
    Selection, Sink, client, rule_catalog,
};
use xlfix_core::{
    emit,
    platform::{Compression, Input, Platform, Runtime},
};

pub struct Native;
pub type Analysis = xlfix_core::Analysis<Native>;

struct Source(File);

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.0.seek(from)
    }
}
impl Input for Source {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.metadata()?.len())
    }
    fn try_clone(&self) -> io::Result<Box<dyn Input>> {
        Ok(Box::new(Self(self.0.try_clone()?)))
    }
    fn runtime(&self) -> Runtime {
        Runtime {
            workers: std::thread::available_parallelism().map_or(1, usize::from),
            spool: |limit| Box::new(tempfile::spooled_tempfile(limit)),
            compression: Compression::Excel,
        }
    }
    fn update_hash(&self, hash: &mut blake3::Hasher, bytes: &[u8], total: u64) {
        // Keep the caller's global Rayon pool untouched.
        static POOL: std::sync::OnceLock<Option<rayon_core::ThreadPool>> =
            std::sync::OnceLock::new();
        if total >= 8 << 20
            && bytes.len() >= 256 << 10
            && let Some(pool) = POOL.get_or_init(|| {
                let workers = self.runtime().workers.min(4);
                if workers < 2 {
                    return None;
                }
                rayon_core::ThreadPoolBuilder::new()
                    .num_threads(workers)
                    .build()
                    .ok()
            })
        {
            pool.install(|| {
                hash.update_rayon(bytes);
            });
        } else {
            hash.update(bytes);
        }
    }
}

impl Platform for Native {
    type Destination = Path;
    type Stage = NamedTempFile;
    fn check(out: &Path, format: &str) -> Result<String> {
        ensure!(
            out.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case(format)),
            "wrong output extension"
        );
        ensure!(!out.exists(), "output exists");
        Ok(out.to_string_lossy().into_owned())
    }
    fn check_client(out: &Path, format: &str) -> client::Result<()> {
        if !out
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(format))
        {
            return Err(client::Code::FormatMismatch.at(client::Stage::Validate));
        }
        if out.exists() {
            return Err(client::Code::OutputExists.at(client::Stage::Validate));
        }
        Ok(())
    }
    fn stage(out: &Path) -> Result<Self::Stage> {
        Ok(NamedTempFile::new_in(
            out.parent().unwrap_or(Path::new(".")),
        )?)
    }
    fn truncate(stage: &mut Self::Stage) -> Result<()> {
        Ok(stage.as_file_mut().set_len(0)?)
    }
    fn publish(tmp: Self::Stage, out: &Path, object: &str, s: &Sink) -> Result<()> {
        sync::sync(object, s, || tmp.as_file().sync_all())?;
        emit(s, "publish", object, 0, 1, "files");
        tmp.persist_noclobber(out)?;
        emit(s, "publish", object, 1, 1, "files");
        Ok(())
    }
}

pub fn open_client(
    path: &Path,
    sink: &client::Listener,
) -> client::Result<client::Session<Native>> {
    let file = File::open(path).map_err(|_| client::Code::Read.at(client::Stage::Inspect))?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    client::Session::open(Box::new(Source(file)), extension, sink)
}

pub fn analyze(path: &Path, scan: Scan, s: &Sink) -> Result<Analysis> {
    xlfix_core::analyze(Box::new(Source(File::open(path)?)), scan, s)
}
/// Complete diagnosis including optional name discovery.
pub fn diagnose(path: &Path, s: &Sink) -> Result<Analysis> {
    analyze_with(path, Scope::Optimize, false, |_| true, s)
}
/// Complete diagnosis with the same bounded reuse as prepare_for().
pub fn prepare(path: &Path, s: &Sink) -> Result<Analysis> {
    analyze_with(path, Scope::Optimize, true, |_| true, s)
}
/// Select costly scans explicitly (blank-styles, extended dead-names, unused-names).
/// For the current default set of scans use diagnose_for or prepare_for.
/// cache_blanks controls bounded reuse of rewritten sheets during execution.
pub fn analyze_with(
    path: &Path,
    scope: Scope,
    cache_blanks: bool,
    requested: impl Fn(&str) -> bool,
    s: &Sink,
) -> Result<Analysis> {
    analyze(path, Scan::select(scope, cache_blanks, requested), s)
}
/// Plan or execute without optional name edits. The report omits name
/// candidates and their dependency metrics. Workbook validation, external
/// link references and blank style guards are independent of this choice.
pub fn analyze_without_name_edits(
    path: &Path,
    scope: Scope,
    blanks: bool,
    cache_blanks: bool,
    s: &Sink,
) -> Result<Analysis> {
    analyze(path, Scan::without_names(scope, blanks, cache_blanks), s)
}
/// Scan through `scope` including default optimizations. Use diagnose() for all actions.
pub fn diagnose_for(path: &Path, scope: Scope, s: &Sink) -> Result<Analysis> {
    let policy = Policy::from(scope);
    analyze_with(path, scope, false, |id| policy.default_optimization(id), s)
}
/// Same diagnosis, with bounded reuse of large sheets for a subsequent execute.
pub fn prepare_for(path: &Path, scope: Scope, s: &Sink) -> Result<Analysis> {
    let policy = Policy::from(scope);
    analyze_with(path, scope, true, |id| policy.default_optimization(id), s)
}
