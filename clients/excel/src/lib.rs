//! One private pipe, one bounded request. The receiver never deletes a path from IPC.
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    path::PathBuf,
};

pub const PIPE_BYTES: usize = 8192;
pub const PIPE_ARG: &str = "--xlfix-pipe-v1";

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "source", deny_unknown_fields)]
pub enum Request {
    External,
    Saved { path: PathBuf, dirty: bool },
    Snapshot { path: PathBuf, name: String },
}

impl Request {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > PIPE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "request too large",
            ));
        }
        Ok(bytes)
    }

    pub fn read(input: impl Read) -> io::Result<Self> {
        let mut bytes = Vec::new();
        input.take(PIPE_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > PIPE_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let job: Self = serde_json::from_slice(&bytes)?;
        match &job {
            Self::Saved { path, .. } | Self::Snapshot { path, .. }
                if !path.is_absolute() || path.to_string_lossy().contains('\0') =>
            {
                Err(io::ErrorKind::InvalidInput.into())
            }
            _ => Ok(job),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_roundtrip_and_bounds() {
        let job = Request::Snapshot {
            path: std::env::temp_dir().join("工作 表.xlsx"),
            name: "簿1".into(),
        };
        assert_eq!(
            Request::read(job.encode().unwrap().as_slice()).unwrap(),
            job
        );
        assert!(Request::read(&[b' '; PIPE_BYTES + 1][..]).is_err());
        assert!(
            Request::read(br#"{"source":"Saved","path":"relative.xlsx","dirty":true}"#.as_slice())
                .is_err()
        );
        assert!(Request::read(br#"{"source":"Unknown"}"#.as_slice()).is_err());
    }
}
