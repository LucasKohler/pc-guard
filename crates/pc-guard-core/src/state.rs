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

        let payload = serde_json::to_vec_pretty(state)?;
        let write_result = (|| -> Result<(), StateError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp_path)?;
            file.write_all(&payload)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp_path, &self.path)?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        write_result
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
