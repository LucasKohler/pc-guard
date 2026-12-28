use serde::{Deserialize, Serialize};

pub const CURRENT_PROFILE_LABEL: &str = "current";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayMode {
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotDetails {
    #[serde(default)]
    pub power_plan: Option<String>,
    #[serde(default)]
    pub displays: Vec<DisplayMode>,
}
