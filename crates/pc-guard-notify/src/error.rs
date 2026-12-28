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
    #[error("resposta inválida da API do Telegram")]
    InvalidResponse,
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
            NotifyError::Network(_) | NotifyError::InvalidResponse => true,
            NotifyError::HttpStatus { status } => *status >= 500 || *status == 429,
            _ => false,
        }
    }

    /// Erros permanentes específicos da mensagem: removem só aquele item da fila.
    pub fn is_message_rejection(&self) -> bool {
        match self {
            NotifyError::ApiRejected => true,
            NotifyError::HttpStatus { status } => *status == 400,
            _ => false,
        }
    }

    pub fn is_auth_error(&self) -> bool {
        matches!(
            self,
            NotifyError::HttpStatus { status } if *status == 401 || *status == 403
        )
    }
}
