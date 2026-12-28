use thiserror::Error;

#[derive(Debug, Error)]
pub enum NotifyError {
    #[error("credencial ausente: {0}")]
    MissingCredential(String),
    #[error("secrets.toml inválido ou ilegível: {0}")]
    Secrets(String),
    #[error("cliente HTTP inválido: {0}")]
    Client(String),
    #[error("erro de rede ao contatar o Telegram: {0}")]
    Network(String),
    #[error("Telegram respondeu HTTP {status}")]
    HttpStatus { status: u16 },
    #[error("API do Telegram rejeitou a mensagem")]
    ApiRejected,
    #[error("erro na fila persistida: {0}")]
    Queue(String),
    #[error("erro de I/O na fila persistida: {0}")]
    Io(#[from] std::io::Error),
}

impl NotifyError {
    pub fn is_retryable(&self) -> bool {
        match self {
            NotifyError::Network(_) => true,
            NotifyError::HttpStatus { status } => *status >= 500 || *status == 429,
            _ => false,
        }
    }
}
