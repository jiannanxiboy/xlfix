//! Same ZIP writer for both arms. Only the raw Deflate stream changes.
use super::deflate as stock;
use crate::platform::Compression as Profile;
use flate2::{Compression, write::DeflateEncoder};
use std::io::{self, Write};

enum Codec {
    Excel(stock::Deflater),
    Fast(DeflateEncoder<Vec<u8>>),
}

pub(super) struct Deflater(Codec);

impl Deflater {
    pub(super) fn new(profile: Profile) -> io::Result<Self> {
        if matches!(profile, Profile::ExperimentalFast) {
            Ok(Self(Codec::Fast(DeflateEncoder::new(
                Vec::new(),
                Compression::fast(),
            ))))
        } else {
            Ok(Self(Codec::Excel(stock::Deflater::new()?)))
        }
    }
    pub(super) fn push(&mut self, data: &[u8], out: &mut impl Write) -> io::Result<()> {
        match &mut self.0 {
            Codec::Excel(stream) => stream.push(data, out),
            Codec::Fast(stream) => {
                stream.write_all(data)?;
                out.write_all(stream.get_ref())?;
                stream.get_mut().clear();
                Ok(())
            }
        }
    }
    pub(super) fn finish(self, out: &mut impl Write) -> io::Result<()> {
        match self.0 {
            Codec::Excel(stream) => stream.finish(out),
            Codec::Fast(stream) => out.write_all(&stream.finish()?),
        }
    }
}
