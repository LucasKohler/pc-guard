use thiserror::Error;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("erro de I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON inválido: {0}")]
    Json(#[from] serde_json::Error),
    #[error("erro de protocolo: {0}")]
    Protocol(String),
    #[cfg(windows)]
    #[error("erro Win32: {0}")]
    Windows(String),
}

#[cfg(windows)]
impl From<windows::core::Error> for IpcError {
    fn from(value: windows::core::Error) -> Self {
        IpcError::Windows(value.to_string())
    }
}
