use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionJobKind {
    EnterGame { force: bool, dry_run: bool },
    EnterWork { dry_run: bool, relaunch_apps: bool },
    EnsureLogin,
    ApplyParsec { dry_run: bool },
    RestoreParsec { dry_run: bool },
    QueryGameWarnings,
    SetDiscordMutePaused { paused: bool },
    RecordDiscordMuteKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionJob {
    pub id: String,
    pub job: SessionJobKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionJobResult {
    pub job_id: String,
    pub ok: bool,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
}
