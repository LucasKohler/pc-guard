use std::sync::Mutex;

use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;

use crate::error::TelemetryError;

pub trait NvmlSource: Send + Sync {
    fn gpu_temp_c(&self) -> Result<f32, TelemetryError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NvmlConfig {
    pub device_index: u32,
}

pub struct NvmlClient {
    device_index: u32,
    nvml: Mutex<Option<Nvml>>,
}

impl NvmlClient {
    pub fn new(config: NvmlConfig) -> Self {
        Self {
            device_index: config.device_index,
            nvml: Mutex::new(None),
        }
    }

    pub fn with_device_index(device_index: u32) -> Self {
        Self::new(NvmlConfig { device_index })
    }
}

impl NvmlSource for NvmlClient {
    fn gpu_temp_c(&self) -> Result<f32, TelemetryError> {
        let mut guard = self
            .nvml
            .lock()
            .map_err(|_| TelemetryError::Nvml("lock do NVML envenenado".to_string()))?;
        if guard.is_none() {
            let nvml = Nvml::init().map_err(|err| TelemetryError::Nvml(err.to_string()))?;
            *guard = Some(nvml);
        }
        let nvml = guard.as_ref().expect("NVML inicializado acima");
        let device = nvml
            .device_by_index(self.device_index)
            .map_err(|err| TelemetryError::Nvml(err.to_string()))?;
        let temp_c = device
            .temperature(TemperatureSensor::Gpu)
            .map_err(|err| TelemetryError::Nvml(err.to_string()))?;
        Ok(temp_c as f32)
    }
}
