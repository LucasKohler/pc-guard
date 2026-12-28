use std::path::{Path, PathBuf};

use pc_guard_ipc::DEFAULT_PIPE_NAME;

pub const SERVICE_NAME: &str = "pc-guard";

/// Caminho padrão da configuração do serviço.
///
/// Respeita `PC_GUARD_CONFIG` quando definido (o mesmo usado pela bandeja);
/// caso contrário usa `%PROGRAMDATA%\pc-guard\config.toml`.
pub fn default_config_path() -> PathBuf {
    if let Ok(path) = std::env::var("PC_GUARD_CONFIG") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    let program_data = std::env::var_os("PROGRAMDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    program_data.join("pc-guard").join("config.toml")
}

/// Nome padrão do Named Pipe IPC.
///
/// Respeita `PC_GUARD_PIPE` quando definido (o mesmo usado pela bandeja).
pub fn default_pipe_name() -> String {
    std::env::var("PC_GUARD_PIPE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PIPE_NAME.to_string())
}

/// SID do usuário autorizado a conectar ao Named Pipe.
///
/// Respeita `PC_GUARD_ALLOWED_USER_SID` quando definido; sem ele o pipe
/// autoriza o usuário atual do processo (que, como LocalSystem, é o SYSTEM).
pub fn default_allowed_user_sid() -> Option<String> {
    std::env::var("PC_GUARD_ALLOWED_USER_SID")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn state_path_for(config_path: &Path) -> PathBuf {
    config_dir(config_path).join("state.json")
}

pub fn alert_queue_path_for(config_path: &Path) -> PathBuf {
    config_dir(config_path).join("alert-queue.json")
}

fn config_dir(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::new(),
    }
}
