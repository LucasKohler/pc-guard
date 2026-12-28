use thiserror::Error;

#[derive(Debug, Error)]
pub enum TelemetryError {
    #[error("HTTP do LibreHardwareMonitor falhou: {0}")]
    Http(String),
    #[error("JSON do LibreHardwareMonitor inválido: {0}")]
    Json(String),
    #[error("leitura WMI do LibreHardwareMonitor falhou: {0}")]
    Wmi(String),
    #[error("NVML indisponível: {0}")]
    Nvml(String),
}
