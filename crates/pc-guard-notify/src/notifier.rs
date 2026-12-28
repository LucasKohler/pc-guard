use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result as AnyResult;
use pc_guard_core::config::TelegramConfig;
use pc_guard_core::ports::{Alert, AlertSink};
use serde::Deserialize;

use crate::credentials::{resolve_credentials, TelegramCredentials};
use crate::error::NotifyError;

pub const DEFAULT_API_BASE_URL: &str = "https://api.telegram.org";

/// Configurações de envio e da fila offline do notificador Telegram.
#[derive(Debug, Clone)]
pub struct NotifierSettings {
    pub api_base_url: String,
    pub queue_path: PathBuf,
    pub max_retries: u32,
    pub base_backoff: Duration,
    pub request_timeout: Duration,
}

impl NotifierSettings {
    pub fn new(queue_path: impl Into<PathBuf>) -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE_URL.to_string(),
            queue_path: queue_path.into(),
            max_retries: 3,
            base_backoff: Duration::from_secs(2),
            request_timeout: Duration::from_secs(10),
        }
    }

    pub fn from_telegram_config(
        config: &TelegramConfig,
        queue_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE_URL.to_string(),
            queue_path: queue_path.into(),
            max_retries: config.max_retries,
            base_backoff: Duration::from_secs(config.base_backoff_secs),
            request_timeout: Duration::from_secs(10),
        }
    }
}

/// Resultado de `TelegramNotifier::send_alert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Sent,
    Queued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrainReport {
    pub delivered: usize,
    pub remaining: usize,
}

#[derive(Debug, Deserialize)]
struct TelegramApiResponse {
    ok: bool,
}

#[derive(Debug)]
enum TargetDrainOutcome {
    NotTracked,
    Pending,
    Delivered,
    Rejected(NotifyError),
}

struct DrainResult {
    delivered: usize,
    remaining: usize,
    target_outcome: TargetDrainOutcome,
}

pub struct TelegramNotifier {
    client: reqwest::blocking::Client,
    credentials: TelegramCredentials,
    settings: NotifierSettings,
}

impl TelegramNotifier {
    pub fn new(
        credentials: TelegramCredentials,
        settings: NotifierSettings,
    ) -> Result<Self, NotifyError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(settings.request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| NotifyError::Client(err.without_url().to_string()))?;

        Ok(Self {
            client,
            credentials,
            settings,
        })
    }

    pub fn from_config(
        config: &TelegramConfig,
        queue_path: impl Into<PathBuf>,
    ) -> Result<Self, NotifyError> {
        let credentials = resolve_credentials(config)?;
        let settings = NotifierSettings::from_telegram_config(config, queue_path);
        Self::new(credentials, settings)
    }

    pub fn send_alert(&self, alert: &Alert) -> Result<SendOutcome, NotifyError> {
        let lock = queue_lock_for(&self.settings.queue_path);
        let _guard = lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut queue = crate::queue::load_queue(&self.settings.queue_path)?;
        if !queue.is_empty() {
            queue.push(alert.clone());
            let target_index = queue.len() - 1;
            crate::queue::save_queue(&self.settings.queue_path, &queue)?;
            let drained = self.drain_locked(&mut queue, Some(target_index))?;
            return match drained.target_outcome {
                TargetDrainOutcome::Delivered => Ok(SendOutcome::Sent),
                TargetDrainOutcome::Rejected(err) => Err(err),
                TargetDrainOutcome::Pending | TargetDrainOutcome::NotTracked => {
                    Ok(SendOutcome::Queued)
                }
            };
        }

        match self.post_alert(alert) {
            Ok(()) => Ok(SendOutcome::Sent),
            Err(err) if err.is_retryable() => {
                queue.push(alert.clone());
                crate::queue::save_queue(&self.settings.queue_path, &queue)?;
                tracing::warn!(
                    pending = queue.len(),
                    error = %err,
                    "alerta persistido na fila offline antes do backoff"
                );
                self.retry_persisted_alert(alert, err, &mut queue)
            }
            Err(err) => {
                tracing::warn!(error = %err, "falha permanente ao enviar alerta");
                Err(err)
            }
        }
    }

    pub fn drain_queue(&self) -> Result<DrainReport, NotifyError> {
        let lock = queue_lock_for(&self.settings.queue_path);
        let _guard = lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut queue = crate::queue::load_queue(&self.settings.queue_path)?;
        let result = self.drain_locked(&mut queue, None)?;
        Ok(DrainReport {
            delivered: result.delivered,
            remaining: result.remaining,
        })
    }

    fn retry_persisted_alert(
        &self,
        alert: &Alert,
        first_error: NotifyError,
        queue: &mut Vec<Alert>,
    ) -> Result<SendOutcome, NotifyError> {
        let mut last_error = first_error;
        let mut retry_attempt: u32 = 0;
        loop {
            if retry_attempt >= self.settings.max_retries {
                tracing::warn!(
                    attempts = retry_attempt + 1,
                    error = %last_error,
                    "falha temporária ao enviar alerta após esgotar tentativas"
                );
                return Ok(SendOutcome::Queued);
            }

            let delay = self.backoff_for(retry_attempt);
            tracing::warn!(
                attempt = retry_attempt + 1,
                delay_ms = delay.as_millis() as u64,
                error = %last_error,
                "falha temporária ao enviar alerta; repetindo"
            );
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            retry_attempt += 1;

            match self.post_alert(alert) {
                Ok(()) => {
                    if !queue.is_empty() {
                        queue.remove(0);
                    }
                    self.finish_send_queue(queue)?;
                    return Ok(SendOutcome::Sent);
                }
                Err(err) if err.is_retryable() => {
                    last_error = err;
                }
                Err(err) if err.is_message_rejection() => {
                    if !queue.is_empty() {
                        queue.remove(0);
                    }
                    self.finish_send_queue(queue)?;
                    tracing::warn!(
                        error = %err,
                        "alerta rejeitado permanentemente; removido da fila"
                    );
                    return Err(err);
                }
                Err(err) => {
                    tracing::warn!(error = %err, "falha permanente ao enviar alerta");
                    return Err(err);
                }
            }
        }
    }

    fn drain_locked(
        &self,
        queue: &mut Vec<Alert>,
        mut target_index: Option<usize>,
    ) -> Result<DrainResult, NotifyError> {
        let mut delivered = 0usize;
        let mut target_outcome = if target_index.is_some() {
            TargetDrainOutcome::Pending
        } else {
            TargetDrainOutcome::NotTracked
        };

        while !queue.is_empty() {
            let alert = queue[0].clone();
            match self.deliver_with_retries(&alert) {
                Ok(()) => {
                    queue.remove(0);
                    crate::queue::save_queue(&self.settings.queue_path, queue)?;
                    delivered += 1;
                    match target_index {
                        Some(0) => {
                            target_outcome = TargetDrainOutcome::Delivered;
                            target_index = None;
                        }
                        Some(index) => target_index = Some(index - 1),
                        None => {}
                    }
                }
                Err(err) if err.is_retryable() => {
                    tracing::warn!(
                        remaining = queue.len(),
                        error = %err,
                        "drenagem interrompida; alertas permanecem na fila"
                    );
                    break;
                }
                Err(err) if err.is_message_rejection() => {
                    queue.remove(0);
                    crate::queue::save_queue(&self.settings.queue_path, queue)?;
                    tracing::warn!(
                        error = %err,
                        "alerta rejeitado permanentemente; removido da fila"
                    );
                    match target_index {
                        Some(0) => {
                            target_outcome = TargetDrainOutcome::Rejected(err);
                            target_index = None;
                        }
                        Some(index) => target_index = Some(index - 1),
                        None => {}
                    }
                }
                Err(err) => {
                    if err.is_auth_error() {
                        tracing::warn!(
                            error = %err,
                            "drenagem interrompida por erro de autenticação"
                        );
                    } else {
                        tracing::warn!(
                            error = %err,
                            "drenagem interrompida por erro permanente"
                        );
                    }
                    return Err(err);
                }
            }
        }

        Ok(DrainResult {
            delivered,
            remaining: queue.len(),
            target_outcome,
        })
    }

    fn deliver_with_retries(&self, alert: &Alert) -> Result<(), NotifyError> {
        let mut attempt: u32 = 0;
        loop {
            match self.post_alert(alert) {
                Ok(()) => return Ok(()),
                Err(err) if err.is_retryable() => {
                    if attempt >= self.settings.max_retries {
                        tracing::warn!(
                            attempts = attempt + 1,
                            error = %err,
                            "falha temporária ao enviar alerta após esgotar tentativas"
                        );
                        return Err(err);
                    }
                    let delay = self.backoff_for(attempt);
                    tracing::warn!(
                        attempt = attempt + 1,
                        delay_ms = delay.as_millis() as u64,
                        error = %err,
                        "falha temporária ao enviar alerta; repetindo"
                    );
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    attempt += 1;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "falha permanente ao enviar alerta");
                    return Err(err);
                }
            }
        }
    }

    fn backoff_for(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
        self.settings.base_backoff.saturating_mul(factor)
    }

    fn post_alert(&self, alert: &Alert) -> Result<(), NotifyError> {
        let url = format!(
            "{}/bot{}/sendMessage",
            self.settings.api_base_url.trim_end_matches('/'),
            self.credentials.bot_token()
        );
        let text = compose_text(alert);
        let payload = serde_json::json!({
            "chat_id": self.credentials.chat_id(),
            "text": text,
        });

        let response = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .map_err(|err| NotifyError::Network(err.without_url().to_string()))?;
        let status = response.status();
        if status.is_success() {
            let body = response
                .text()
                .map_err(|err| NotifyError::Network(err.without_url().to_string()))?;
            let api: TelegramApiResponse =
                serde_json::from_str(&body).map_err(|_| NotifyError::InvalidResponse)?;
            if !api.ok {
                return Err(NotifyError::ApiRejected);
            }
            Ok(())
        } else {
            Err(NotifyError::HttpStatus {
                status: status.as_u16(),
            })
        }
    }

    fn finish_send_queue(&self, queue: &[Alert]) -> Result<(), NotifyError> {
        if queue.is_empty() {
            match std::fs::remove_file(&self.settings.queue_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(NotifyError::Io(err)),
            }
        } else {
            crate::queue::save_queue(&self.settings.queue_path, queue)
        }
    }
}

fn compose_text(alert: &Alert) -> String {
    let title = alert.title.trim();
    let message = alert.message.trim();
    match (title.is_empty(), message.is_empty()) {
        (true, _) => alert.message.clone(),
        (false, true) => alert.title.clone(),
        (false, false) => format!("{}\n\n{}", alert.title, alert.message),
    }
}

fn queue_lock_for(path: &Path) -> Arc<Mutex<()>> {
    static QUEUE_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let locks = QUEUE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = normalize_queue_path(path);
    let mut map = locks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn normalize_queue_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => path.to_path_buf(),
        }
    };
    let absolute = lexical_normalize(&absolute);
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = absolute.as_path();
    loop {
        if let Ok(mut canonical) = std::fs::canonicalize(cursor) {
            for part in suffix.iter().rev() {
                canonical.push(part);
            }
            return canonical;
        }
        match (cursor.parent(), cursor.file_name()) {
            (Some(parent), Some(name)) => {
                suffix.push(name.to_os_string());
                cursor = parent;
            }
            _ => return absolute,
        }
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else if !matches!(
                    normalized.components().next_back(),
                    Some(Component::RootDir) | Some(Component::Prefix(_))
                ) {
                    normalized.push(component.as_os_str());
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

impl AlertSink for TelegramNotifier {
    /// Entrega o alerta ou o persiste na fila offline; nesse caso retorna `Ok(())`
    /// porque o alerta foi aceito e será reenviado por `drain_queue`.
    fn send(&self, alert: &Alert) -> AnyResult<()> {
        self.send_alert(alert)?;
        Ok(())
    }
}
