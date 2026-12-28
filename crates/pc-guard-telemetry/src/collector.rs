use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use pc_guard_core::ports::{Telemetry, TelemetrySource};

use crate::error::TelemetryError;
use crate::lhm::{LhmConfig, LhmHttpClient, LhmSource, LhmTransport, WmiLhmClient};
use crate::nvml::{NvmlClient, NvmlConfig, NvmlSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TelemetrySourceKind {
    LibreHardwareMonitor,
    Nvml,
}

impl TelemetrySourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LibreHardwareMonitor => "librehardwaremonitor",
            Self::Nvml => "nvml",
        }
    }
}

impl fmt::Display for TelemetrySourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnavailableSource {
    pub source: TelemetrySourceKind,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TelemetrySnapshot {
    pub timestamp: DateTime<Utc>,
    pub telemetry: Telemetry,
    pub unavailable_sources: Vec<UnavailableSource>,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            timestamp: Utc::now(),
            telemetry: Telemetry {
                cpu_temp_c: None,
                gpu_temp_c: None,
                fan_rpms: Vec::new(),
            },
            unavailable_sources: Vec::new(),
        }
    }
}

impl TelemetrySnapshot {
    pub fn is_source_unavailable(&self, source: TelemetrySourceKind) -> bool {
        self.unavailable_sources
            .iter()
            .any(|entry| entry.source == source)
    }

    pub fn unavailable_reason(&self, source: TelemetrySourceKind) -> Option<&str> {
        self.unavailable_sources
            .iter()
            .find(|entry| entry.source == source)
            .map(|entry| entry.reason.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TelemetryConfig {
    pub lhm: LhmConfig,
    pub nvml: NvmlConfig,
}

pub struct TelemetryCollector {
    lhm: Arc<dyn LhmSource>,
    nvml: Arc<dyn NvmlSource>,
}

impl TelemetryCollector {
    pub fn new(config: TelemetryConfig) -> Result<Self, TelemetryError> {
        let nvml: Arc<dyn NvmlSource> = Arc::new(NvmlClient::new(config.nvml));
        Self::from_config_with_nvml(config, nvml)
    }

    /// Monta o coletor com as fontes LHM configuradas e uma fonte NVML injetada.
    pub fn from_config_with_nvml(
        config: TelemetryConfig,
        nvml: Arc<dyn NvmlSource>,
    ) -> Result<Self, TelemetryError> {
        let lhm: Arc<dyn LhmSource> = match &config.lhm.transport {
            LhmTransport::Http { endpoint, timeout } => Arc::new(LhmHttpClient::with_timeout(
                endpoint.clone(),
                *timeout,
            )?),
            LhmTransport::Wmi { namespace, class } => {
                Arc::new(WmiLhmClient::new(namespace.clone(), class.clone()))
            }
        };
        Ok(Self { lhm, nvml })
    }

    pub fn with_sources(
        lhm: Arc<dyn LhmSource>,
        nvml: Arc<dyn NvmlSource>,
    ) -> Self {
        Self { lhm, nvml }
    }

    /// Coleta as fontes com degradação graciosa e reporta quais falharam.
    pub fn sample_snapshot(&self) -> TelemetrySnapshot {
        let mut snapshot = TelemetrySnapshot::default();
        let mut lhm_gpu_temp_c = None;

        match self.lhm.read() {
            Ok(readings) => {
                snapshot.telemetry.cpu_temp_c = readings.cpu_temp_c;
                snapshot.telemetry.gpu_temp_c = readings.gpu_temp_c;
                snapshot.telemetry.fan_rpms = readings.fan_rpms;
                lhm_gpu_temp_c = readings.gpu_temp_c;
            }
            Err(err) => {
                let reason = err.to_string();
                tracing::warn!(
                    source = TelemetrySourceKind::LibreHardwareMonitor.as_str(),
                    error = %reason,
                    "fonte de telemetria indisponível"
                );
                snapshot.unavailable_sources.push(UnavailableSource {
                    source: TelemetrySourceKind::LibreHardwareMonitor,
                    reason,
                });
            }
        }

        match self.nvml.gpu_temp_c() {
            Ok(temp_c) => {
                snapshot.telemetry.gpu_temp_c = Some(temp_c);
            }
            Err(err) => {
                let reason = err.to_string();
                tracing::warn!(
                    source = TelemetrySourceKind::Nvml.as_str(),
                    error = %reason,
                    "fonte de telemetria indisponível"
                );
                snapshot.unavailable_sources.push(UnavailableSource {
                    source: TelemetrySourceKind::Nvml,
                    reason,
                });
                snapshot.telemetry.gpu_temp_c = lhm_gpu_temp_c;
            }
        }

        snapshot
    }
}

impl TelemetrySource for TelemetryCollector {
    fn sample(&self) -> anyhow::Result<Telemetry> {
        Ok(self.sample_snapshot().telemetry)
    }
}
