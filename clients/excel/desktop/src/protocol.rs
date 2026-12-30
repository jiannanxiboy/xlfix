//! Typed and versioned page protocol, separate from the add-in's pipe protocol.
//! No command accepts a path, URL, script, raw workbook, or execution plan.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use xlfix_bridge::Request;
use xlfix_native::{
    Options,
    client::{self, Code, Recovery, Stage},
};

pub const BRIDGE: u32 = 1;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Ready {
        bridge: u32,
        protocol: String,
    },
    Painted {},
    Pick {},
    Drop {},
    Home {},
    Reveal {},
    Analyze {
        ticket: u32,
        request: u32,
    },
    Preview {
        ticket: u32,
        request: u32,
        options: Options,
    },
    Execute {
        ticket: u32,
        request: u32,
        singles: bool,
        selected: Vec<String>,
        confirmed: Vec<String>,
    },
    Cancel {
        ticket: u32,
    },
    Release {
        ticket: u32,
    },
    Review {
        ticket: u32,
    },
}
impl Command {
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() <= client::REQUEST_BYTES)
            .then(|| serde_json::from_str(text).ok())
            .flatten()
    }
}

#[derive(Serialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    External,
    Saved,
    Dirty,
    Snapshot,
}

#[derive(Serialize)]
pub struct FileInfo {
    pub ticket: u32,
    pub name: String,
    pub size: u64,
    pub origin: Origin,
    pub catalog: client::Capabilities,
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(skip)]
    pub format: &'static str,
}

impl FileInfo {
    pub fn from_request(ticket: u32, req: Request) -> Result<Self, &'static str> {
        match req {
            Request::Saved { path, dirty } => Self::open(
                ticket,
                path,
                if dirty { Origin::Dirty } else { Origin::Saved },
                None,
            ),
            Request::Snapshot { path, name } => {
                Self::open(ticket, path, Origin::Snapshot, Some(name))
            }
            Request::External => Err("READ"),
        }
    }

    pub fn open(
        ticket: u32,
        path: PathBuf,
        origin: Origin,
        label: Option<String>,
    ) -> Result<Self, &'static str> {
        if !path.is_absolute() {
            return Err("READ");
        }
        let format = match path
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "xlsx" => "xlsx",
            "xls" => "xls",
            "xlsm" => return Err("MACRO_ENABLED"),
            "xlsb" => return Err("BINARY_WORKBOOK"),
            _ => return Err("UNSUPPORTED_FORMAT"),
        };
        let meta = path.metadata().map_err(|_| "READ")?;
        if !meta.is_file() {
            return Err("READ");
        }
        let size = meta.len();
        let catalog = client::capabilities();
        if size == 0 {
            return Err("EMPTY");
        }
        if size > catalog.limits.input_bytes {
            return Err("TOO_LARGE");
        }
        let mut name = match label {
            None => path
                .file_name()
                .ok_or("READ")?
                .to_string_lossy()
                .into_owned(),
            Some(label) => {
                let safe = Path::new(&label)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty() && !s.contains([':', '*', '?', '"', '<', '>', '|']))
                    .unwrap_or("工作簿");
                if Path::new(safe)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
                {
                    safe.to_owned()
                } else {
                    format!("{safe}.{format}")
                }
            }
        };
        name.retain(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        });
        Ok(Self {
            ticket,
            name,
            size,
            origin,
            catalog,
            path,
            format,
        })
    }

    pub fn title(&self, state: &str) -> String {
        let origin = match self.origin {
            Origin::Saved => "已保存版本",
            Origin::Dirty => "已保存版本 · 未包含当前未保存的改动",
            Origin::Snapshot => "当前编辑快照",
            Origin::External => "外部文件",
        };
        format!("xlfix · {origin} · {} · {state}", self.name)
    }
    pub fn folder(&self) -> Option<&Path> {
        if self.origin == Origin::Snapshot {
            None
        } else {
            self.path.parent()
        }
    }
}

#[derive(Serialize)]
pub struct Reply<T> {
    pub ticket: u32,
    pub request: u32,
    #[serde(flatten)]
    pub body: T,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer<'a> {
    Ok {
        data: Option<&'a serde_json::value::RawValue>,
    },
    Failure {
        error: client::Failure,
        picker: bool,
    },
    #[serde(rename = "failure")]
    Interrupted { error: Interrupted },
}

#[derive(Serialize)]
pub struct Interrupted {
    code: &'static str,
    stage: Stage,
    recovery: Recovery,
    engine_version: &'static str,
    protocol_version: &'static str,
}

impl Answer<'_> {
    pub fn interrupted(cancelled: bool, stage: Stage) -> Self {
        Self::Interrupted {
            error: Interrupted {
                code: if cancelled { "CANCELLED" } else { "RUNTIME" },
                stage,
                recovery: Recovery::Restart,
                engine_version: client::ENGINE_VERSION,
                protocol_version: client::PROTOCOL_VERSION,
            },
        }
    }
    pub fn failure(mut error: client::Failure, picker: bool) -> Self {
        if picker
            && matches!(
                error.code,
                Code::Write | Code::FormatMismatch | Code::OutputExists
            )
        {
            error.recovery = Recovery::ChooseDestination;
        }
        Self::Failure { error, picker }
    }
}
