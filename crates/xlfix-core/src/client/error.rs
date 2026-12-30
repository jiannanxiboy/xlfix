use super::{ENGINE_VERSION, PROTOCOL_VERSION, Stage};
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Code {
    Protocol,
    InvalidState,
    InvalidRequest,
    Selection,
    InvalidPlan,
    DuplicateAction,
    InputChanged,
    ConfirmationRequired,
    FormatMismatch,
    UnsupportedFormat,
    UnsupportedBiff,
    MacroEnabled,
    BinaryWorkbook,
    Encrypted,
    Signed,
    Corrupt,
    TooLarge,
    ZipLimit,
    Read,
    Write,
    OutputExists,
    Publish,
    Capacity,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    Upgrade,
    Restart,
    ReviseOptions,
    Replan,
    Reanalyze,
    Confirm,
    ChooseFile,
    UseNative,
    ChooseDestination,
    ReduceFile,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Failure {
    pub protocol_version: &'static str,
    pub engine_version: &'static str,
    pub code: Code,
    pub stage: Stage,
    pub recovery: Recovery,
}
pub type Result<T> = std::result::Result<T, Failure>;

impl Code {
    pub fn at(self, stage: Stage) -> Failure {
        use Code::*;
        use Recovery::*;
        let recovery = match self {
            Protocol => Upgrade,
            InvalidState => Restart,
            InvalidRequest | Selection => ReviseOptions,
            DuplicateAction | InvalidPlan => Replan,
            InputChanged | Read => Reanalyze,
            ConfirmationRequired => Confirm,
            OutputExists | Publish | Write => ChooseDestination,
            Capacity => UseNative,
            TooLarge | ZipLimit => ReduceFile,
            FormatMismatch | UnsupportedFormat | UnsupportedBiff | MacroEnabled
            | BinaryWorkbook | Encrypted | Signed | Corrupt => ChooseFile,
        };
        Failure {
            protocol_version: PROTOCOL_VERSION,
            engine_version: ENGINE_VERSION,
            code: self,
            stage,
            recovery,
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.code == Code::InputChanged {
            return f.write_str("input changed");
        }
        write!(f, "{:?} at {:?}", self.code, self.stage)
    }
}
impl std::error::Error for Failure {}
