use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const IPC_VERSION: u8 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcRequest {
    pub version: u8,
    pub id: String,
    pub command: IpcCommand,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcCommand {
    GetStatus,
    ListProfiles,
    ApplyProfile {
        name: String,
        dry_run: bool,
        #[serde(default)]
        force: bool,
    },
    RevertProfile,
    ReloadConfig,
    SendTestAlert {
        #[serde(default)]
        message: Option<String>,
    },
    SessionHello,
    SessionPoll,
    SessionComplete {
        job_id: String,
        ok: bool,
        #[serde(default)]
        payload: Option<Value>,
        #[serde(default)]
        error: Option<String>,
    },
    ReportParsec {
        guests: Vec<String>,
    },
    ReportDiscordMute {
        paused: bool,
        holding: bool,
        apps: Vec<String>,
    },
    GetGameWarnings,
    EnsureLogin,
    SetDiscordMutePaused {
        paused: bool,
    },
    RecordDiscordMuteKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcResponse {
    pub version: u8,
    pub id: String,
    pub ok: bool,
    pub payload: Option<Value>,
    pub error: Option<String>,
}

impl IpcRequest {
    pub fn new(id: impl Into<String>, command: IpcCommand) -> Self {
        Self {
            version: IPC_VERSION,
            id: id.into(),
            command,
        }
    }
}

impl IpcResponse {
    pub fn success(request: &IpcRequest, payload: Option<Value>) -> Self {
        Self {
            version: request.version,
            id: request.id.clone(),
            ok: true,
            payload,
            error: None,
        }
    }

    pub fn error(request: &IpcRequest, error: impl Into<String>) -> Self {
        Self {
            version: request.version,
            id: request.id.clone(),
            ok: false,
            payload: None,
            error: Some(error.into()),
        }
    }
}
