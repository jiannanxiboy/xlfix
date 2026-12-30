//! The engine never opens paths, publishes partial bytes or chooses a thread count.
use crate::Sink;
use anyhow::Result;
use std::io::{self, Read, Seek, Write};

pub trait Scratch: Read + Write + Seek + Send {}
impl<T: Read + Write + Seek + Send> Scratch for T {}

#[derive(Clone, Copy)]
pub enum Compression {
    Excel,
    /// Differential testing only. This can change size-fallback decisions.
    ExperimentalFast,
}

#[derive(Clone, Copy)]
pub struct Runtime {
    pub workers: usize,
    pub spool: fn(usize) -> Box<dyn Scratch>,
    pub compression: Compression,
}

pub type File = Box<dyn Input>;
pub trait Input: Read + Seek + Send {
    fn size(&self) -> io::Result<u64>;
    fn try_clone(&self) -> io::Result<File>;
    fn runtime(&self) -> Runtime;
    fn update_hash(&self, hash: &mut blake3::Hasher, bytes: &[u8], _total: u64) {
        hash.update(bytes);
    }
}

/// A stage must be empty and private until publish. Dropping it aborts the write.
pub trait Platform {
    type Destination: ?Sized;
    type Stage: Read + Write + Seek;
    fn check(out: &Self::Destination, format: &str) -> Result<String>;
    fn check_client(out: &Self::Destination, format: &str) -> crate::client::Result<()> {
        Self::check(out, format)
            .map(drop)
            .map_err(|_| crate::client::Code::OutputExists.at(crate::client::Stage::Validate))
    }
    fn stage(out: &Self::Destination) -> Result<Self::Stage>;
    fn truncate(stage: &mut Self::Stage) -> Result<()>;
    fn publish(
        stage: Self::Stage,
        out: &Self::Destination,
        object: &str,
        sink: &Sink,
    ) -> Result<()>;
}
