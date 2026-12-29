use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const DEFAULT_MAX_BYTES: u64 = 1_048_576;

/// Caminho padrão do log persistente: `%PROGRAMDATA%\pc-guard\pc-guard.log`.
pub fn default_log_path() -> PathBuf {
    let program_data = std::env::var_os("PROGRAMDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    program_data.join("pc-guard").join("pc-guard.log")
}

pub fn append_log_line(path: &Path, message: &str) {
    let _ = RotatingLog::new(path, DEFAULT_MAX_BYTES).append(message);
}

/// Log em arquivo com rotação simples: ao passar de `max_bytes`, o atual vira `.1`.
pub struct RotatingLog {
    path: PathBuf,
    max_bytes: u64,
    lock: Mutex<()>,
}

impl RotatingLog {
    pub fn new(path: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            path: path.into(),
            max_bytes: max_bytes.max(1),
            lock: Mutex::new(()),
        }
    }

    pub fn append(&self, message: &str) -> io::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        self.rotate_if_needed()?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(file, "{message}")?;
        Ok(())
    }

    fn rotate_if_needed(&self) -> io::Result<()> {
        let Ok(meta) = fs::metadata(&self.path) else {
            return Ok(());
        };
        if meta.len() < self.max_bytes {
            return Ok(());
        }
        let backup = backup_path(&self.path);
        let _ = fs::remove_file(&backup);
        fs::rename(&self.path, backup)?;
        Ok(())
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".1");
    PathBuf::from(backup)
}

impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        for line in text.lines() {
            if !line.is_empty() {
                self.append(line)?;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
