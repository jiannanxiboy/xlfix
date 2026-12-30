//! Session-local cancellation and publication, without changing CLI or browser semantics.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering::SeqCst},
    },
};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
};
use xlfix_core::{
    emit,
    platform::{self, Compression, Input, Platform, Runtime},
};
use xlfix_native::{
    Native, Sink,
    client::{self, Code, Stage},
};

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;

#[derive(Clone, Default)]
pub struct Control(Arc<AtomicU8>);

impl Control {
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(RUNNING, CANCELLED, SeqCst, SeqCst)
            .is_ok()
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(SeqCst) == CANCELLED
    }
    pub fn committing(&self) -> bool {
        self.0.load(SeqCst) == COMMITTING
    }
    fn check(&self) -> io::Result<()> {
        // Interrupted is automatically retried by read_exact / write_all.
        if self.cancelled() {
            Err(io::Error::other("cancelled"))
        } else {
            Ok(())
        }
    }
    fn commit(&self) -> Result<()> {
        ensure!(
            self.0
                .compare_exchange(RUNNING, COMMITTING, SeqCst, SeqCst)
                .is_ok(),
            "cancelled"
        );
        Ok(())
    }
}

pub struct Checked<T>(T, Control);
impl<T: Read> Read for Checked<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1.check()?;
        self.0.read(buf)
    }
}
impl<T: Seek> Seek for Checked<T> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.1.check()?;
        self.0.seek(pos)
    }
}
impl<T: Write> Write for Checked<T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.1.check()?;
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.1.check()?;
        self.0.flush()
    }
}
impl Input for Checked<File> {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.metadata()?.len())
    }
    fn try_clone(&self) -> io::Result<platform::File> {
        self.1.check()?;
        Ok(Box::new(Self(self.0.try_clone()?, self.1.clone())))
    }
    fn runtime(&self) -> Runtime {
        Runtime {
            workers: std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(4),
            spool: |limit| Box::new(tempfile::spooled_tempfile(limit)),
            compression: Compression::Excel,
        }
    }
    fn update_hash(&self, hash: &mut blake3::Hasher, bytes: &[u8], total: u64) {
        static POOL: OnceLock<Option<rayon_core::ThreadPool>> = OnceLock::new();
        if total >= 8 << 20
            && bytes.len() >= 256 << 10
            && let Some(pool) = POOL.get_or_init(|| {
                rayon_core::ThreadPoolBuilder::new()
                    .num_threads(self.runtime().workers)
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

// The engine rechecks bytes through the original open handle. Excel may instead
// replace the file under the same name, so also check the path's Windows file ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    volume: u32,
    index: u64,
    modified: u64,
    size: u64,
}
fn stamp(f: &File) -> io::Result<Stamp> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let pair = |hi: u32, lo: u32| (u64::from(hi) << 32) | u64::from(lo);
    Ok(Stamp {
        volume: info.dwVolumeSerialNumber,
        index: pair(info.nFileIndexHigh, info.nFileIndexLow),
        modified: pair(
            info.ftLastWriteTime.dwHighDateTime,
            info.ftLastWriteTime.dwLowDateTime,
        ),
        size: pair(info.nFileSizeHigh, info.nFileSizeLow),
    })
}

pub struct Source {
    path: PathBuf,
    initial: Stamp,
    control: Control,
}
impl Source {
    pub fn open<T>(
        path: PathBuf,
        control: Control,
        inspect: impl FnOnce(platform::File, &str) -> client::Result<T>,
    ) -> client::Result<(Self, T)> {
        let err = |_| Code::Read.at(Stage::Inspect);
        let file = File::open(&path).map_err(err)?;
        let initial = stamp(&file).map_err(err)?;
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let session = inspect(Box::new(Checked(file, control.clone())), ext)?;
        let source = Self {
            path,
            initial,
            control,
        };
        source.verify()?;
        Ok((source, session))
    }
    pub fn size(&self) -> u64 {
        self.initial.size
    }
    pub fn verify(&self) -> client::Result<()> {
        if File::open(&self.path).and_then(|f| stamp(&f)).ok() != Some(self.initial) {
            return Err(Code::InputChanged.at(Stage::Recheck));
        }
        Ok(())
    }
}

fn valid_name(path: &Path, format: &str) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .is_some_and(|s| !s.to_string_lossy().contains(':'))
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
}
pub fn check_name(path: &Path, format: &str) -> client::Result<()> {
    if !valid_name(path, format) {
        return Err(Code::FormatMismatch.at(Stage::Validate));
    }
    if path.try_exists().unwrap_or(true) {
        return Err(Code::OutputExists.at(Stage::Validate));
    }
    Ok(())
}

pub struct Destination {
    pub path: PathBuf,
    pub source: Source,
}
pub struct Desktop;
impl Platform for Desktop {
    type Destination = Destination;
    type Stage = Checked<NamedTempFile>;

    fn check(dest: &Destination, format: &str) -> Result<String> {
        Native::check(&dest.path, format)
    }
    fn check_client(dest: &Destination, format: &str) -> client::Result<()> {
        dest.source.verify()?;
        if !valid_name(&dest.path, format) {
            return Err(Code::FormatMismatch.at(Stage::Validate));
        }
        Native::check_client(&dest.path, format)
    }
    fn stage(dest: &Destination) -> Result<Self::Stage> {
        dest.source.control.check()?;
        Ok(Checked(
            Native::stage(&dest.path)?,
            dest.source.control.clone(),
        ))
    }
    fn truncate(tmp: &mut Self::Stage) -> Result<()> {
        Native::truncate(&mut tmp.0)
    }
    fn publish(tmp: Self::Stage, dest: &Destination, object: &str, sink: &Sink) -> Result<()> {
        tmp.1.check()?;
        emit(sink, "sync", object, 0, 1, "files");
        tmp.0.as_file().sync_all()?;
        emit(sink, "sync", object, 1, 1, "files");
        dest.source.verify()?;
        // Exactly one of Cancel and Commit wins. After Commit, always report the real result.
        tmp.1.commit()?;
        emit(sink, "publish", object, 0, 1, "files");
        tmp.0.persist_noclobber(&dest.path)?;
        emit(sink, "publish", object, 1, 1, "files");
        Ok(())
    }
}
