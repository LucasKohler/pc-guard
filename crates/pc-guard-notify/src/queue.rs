use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use pc_guard_core::ports::Alert;
use serde::{Deserialize, Serialize};

use crate::error::NotifyError;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize)]
struct StoredAlert {
    title: String,
    message: String,
}

impl From<&Alert> for StoredAlert {
    fn from(alert: &Alert) -> Self {
        Self {
            title: alert.title.clone(),
            message: alert.message.clone(),
        }
    }
}

impl From<StoredAlert> for Alert {
    fn from(stored: StoredAlert) -> Self {
        Self {
            title: stored.title,
            message: stored.message,
        }
    }
}

pub(crate) fn load_queue(path: &Path) -> Result<Vec<Alert>, NotifyError> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(NotifyError::Io(err)),
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let stored: Vec<StoredAlert> = serde_json::from_str(&raw)
        .map_err(|err| NotifyError::Queue(format!("JSON inválido na fila: {err}")))?;
    Ok(stored.into_iter().map(Alert::from).collect())
}

pub(crate) fn save_queue(path: &Path, alerts: &[Alert]) -> Result<(), NotifyError> {
    let stored: Vec<StoredAlert> = alerts.iter().map(StoredAlert::from).collect();
    let json = serde_json::to_vec_pretty(&stored)
        .map_err(|err| NotifyError::Queue(format!("falha ao serializar fila: {err}")))?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("alert-queue.json");
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = path.with_file_name(format!(
        ".{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        seq
    ));

    let mut file = match File::create(&temp_path) {
        Ok(file) => file,
        Err(err) => return Err(NotifyError::Io(err)),
    };
    let write_result = file.write_all(&json).and_then(|_| file.sync_all());
    drop(file);

    let finalize_result = write_result.and_then(|_| fs::rename(&temp_path, path));
    if let Err(err) = finalize_result {
        let _ = fs::remove_file(&temp_path);
        return Err(NotifyError::Io(err));
    }

    sync_parent(path);
    Ok(())
}

#[cfg(unix)]
fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) {}
