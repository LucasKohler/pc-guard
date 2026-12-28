use chrono::{DateTime, Utc};

use crate::config::ProfileConfig;
use crate::state::ProfileSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerEvent {
    pub record_id: u64,
    pub event_id: u32,
    pub timestamp: DateTime<Utc>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Telemetry {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub fan_rpms: Vec<u32>,
}

impl Telemetry {
    pub fn max_temp_c(&self) -> Option<f32> {
        match (self.cpu_temp_c, self.gpu_temp_c) {
            (Some(cpu), Some(gpu)) => Some(cpu.max(gpu)),
            (Some(cpu), None) => Some(cpu),
            (None, Some(gpu)) => Some(gpu),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileApplyReport {
    pub dry_run: bool,
    pub actions: Vec<String>,
}

pub trait PowerEventSource: Send + Sync {
    fn poll_power_events(&self) -> anyhow::Result<Vec<PowerEvent>>;
}

pub trait TelemetrySource: Send + Sync {
    fn sample(&self) -> anyhow::Result<Telemetry>;
}

pub trait AlertSink: Send + Sync {
    fn send(&self, alert: &Alert) -> anyhow::Result<()>;
}

pub trait ProfileBackend: Send + Sync {
    fn list_profiles(&self) -> anyhow::Result<Vec<String>>;
    fn apply(&self, profile: &ProfileConfig, dry_run: bool) -> anyhow::Result<ProfileApplyReport>;
    fn revert_profile(&self) -> anyhow::Result<()>;
    fn snapshot_current(&self) -> anyhow::Result<Option<ProfileSnapshot>>;
}
