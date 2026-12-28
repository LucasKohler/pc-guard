use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum StateError {
    #[error("erro de I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON inválido: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProfileSnapshot {
    pub profile: String,
    pub captured_at: DateTime<Utc>,
    pub details: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct State {
    #[serde(default)]
    pub last_power_record_id: Option<u64>,
    #[serde(default)]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub previous_snapshot: Option<ProfileSnapshot>,
    #[serde(default)]
    pub closed_pieces: Vec<String>,
    #[serde(default)]
    pub orca_resume: Vec<OrcaResumeAgent>,
    #[serde(default)]
    pub orca_closed_at: Option<String>,
    #[serde(default)]
    pub parsec_saved_mode: Option<SavedDisplayMode>,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub busy_step: String,
    #[serde(default)]
    pub last_result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrcaResumeAgent {
    pub id: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedDisplayMode {
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone)]
pub struct StateStore {
    path: PathBuf,
}

impl StateStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<State, StateError> {
        match fs::read_to_string(&self.path) {
            Ok(raw) => Ok(serde_json::from_str(&raw)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(err) => Err(StateError::Io(err)),
        }
    }

    pub fn save(&self, state: &State) -> Result<(), StateError> {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        if let Some(parent) = &parent {
            fs::create_dir_all(parent)?;
        }

        let file_name = self
            .path
            .file_name()
            .ok_or_else(|| {
                StateError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "caminho de state.json sem nome de arquivo",
                ))
            })?
            .to_string_lossy()
            .into_owned();
        let directory = parent.unwrap_or_else(|| PathBuf::from("."));
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let temp_path = directory.join(format!(
            ".{file_name}.{}.{}.tmp",
            std::process::id(),
            unique
        ));

        self.save_with_temp_path(state, &temp_path)
    }

    fn save_with_temp_path(&self, state: &State, temp_path: &Path) -> Result<(), StateError> {
        let payload = serde_json::to_vec_pretty(state)?;

        // Se create_new falhar (ex.: AlreadyExists), o arquivo não é nosso e não
        // pode ser removido no tratamento de erro.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temp_path)?;

        let write_result = (|| -> std::io::Result<()> {
            file.write_all(&payload)?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);

        if let Err(err) = write_result {
            let _ = fs::remove_file(temp_path);
            return Err(StateError::Io(err));
        }

        if let Err(err) = fs::rename(temp_path, &self.path) {
            let _ = fs::remove_file(temp_path);
            return Err(StateError::Io(err));
        }

        Ok(())
    }

    pub fn mark_power_record_processed(
        &self,
        state: &mut State,
        record_id: u64,
    ) -> Result<bool, StateError> {
        if Self::is_power_record_duplicate(state, record_id) {
            return Ok(false);
        }
        let mut updated = state.clone();
        updated.last_power_record_id = Some(record_id);
        self.save(&updated)?;
        *state = updated;
        Ok(true)
    }

    pub fn is_power_record_duplicate(state: &State, record_id: u64) -> bool {
        state
            .last_power_record_id
            .map(|last| record_id <= last)
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_create_new_does_not_delete_preexisting_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        let temp = dir.path().join(".state.json.preexisting.tmp");
        let sentinel = "conteudo preexistente";
        fs::write(&temp, sentinel).unwrap();

        let store = StateStore::new(&target);
        let err = store
            .save_with_temp_path(&State::default(), &temp)
            .expect_err("create_new deve falhar com AlreadyExists");

        match err {
            StateError::Io(io_err) => {
                assert_eq!(io_err.kind(), std::io::ErrorKind::AlreadyExists)
            }
            other => panic!("erro inesperado: {other:?}"),
        }
        assert_eq!(fs::read_to_string(&temp).unwrap(), sentinel);
        assert!(!target.exists());
    }
}
