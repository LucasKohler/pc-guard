use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProfilesError {
    #[error("modo de monitor não suportado para {device}: {width}x{height}@{refresh_hz}Hz")]
    UnsupportedDisplayMode {
        device: String,
        width: u32,
        height: u32,
        refresh_hz: u32,
    },
    #[error("snapshot da configuração atual indisponível")]
    SnapshotUnavailable,
    #[error("nenhum snapshot anterior para reverter")]
    NoSnapshot,
    #[error("detalhes de snapshot inválidos: {0}")]
    InvalidSnapshot(String),
    #[error("perfil desconhecido: {0}")]
    ProfileNotFound(String),
    #[error("plano de energia inválido '{plan}': {reason}")]
    InvalidPowerPlan { plan: String, reason: String },
    #[error("executável do app '{name}' não encontrado: {path}")]
    MissingExecutable { name: String, path: String },
    #[error("falha ao aplicar perfil: {apply}; rollback também falhou: {rollback}")]
    RollbackFailed { apply: String, rollback: String },
}
