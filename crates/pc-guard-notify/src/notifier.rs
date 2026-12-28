use std::path::PathBuf;
use std::sync::Mutex;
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
    #[serde(default)]
    ok: bool,
}

pub struct TelegramNotifier {
    client: reqwest::blocking::Client,
    credentials: TelegramCredentials,
    settings: NotifierSettings,
    queue_lock: Mutex<()>,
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
            queue_lock: Mutex::new(()),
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
        let _guard = self
            .queue_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match self.deliver_with_retries(alert) {
            Ok(()) => Ok(SendOutcome::Sent),
            Err(err) if err.is_retryable() => {
                let mut queue = crate::queue::load_queue(&self.settings.queue_path)?;
                queue.push(alert.clone());
                crate::queue::save_queue(&self.settings.queue_path, &queue)?;
                tracing::warn!(
                    pending = queue.len(),
                    "alerta persistido na fila offline para reenvio posterior"
                );
                Ok(SendOutcome::Queued)
            }
            Err(err) => Err(err),
        }
    }

    pub fn drain_queue(&self) -> Result<DrainReport, NotifyError> {
        let _guard = self
            .queue_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut queue = crate::queue::load_queue(&self.settings.queue_path)?;
        let mut delivered = 0usize;

        while !queue.is_empty() {
            let alert = queue[0].clone();
            match self.deliver_with_retries(&alert) {
                Ok(()) => {
                    queue.remove(0);
                    crate::queue::save_queue(&self.settings.queue_path, &queue)?;
                    delivered += 1;
                }
                Err(err) if err.is_retryable() => {
                    tracing::warn!(
                        remaining = queue.len(),
                        error = %err,
                        "drenagem interrompida; alertas permanecem na fila"
                    );
                    break;
                }
                Err(err) => return Err(err),
            }
        }

        Ok(DrainReport {
            delivered,
            remaining: queue.len(),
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
            if let Ok(api) = serde_json::from_str::<TelegramApiResponse>(&body) {
                if !api.ok {
                    return Err(NotifyError::ApiRejected);
                }
            }
            Ok(())
        } else {
            Err(NotifyError::HttpStatus {
                status: status.as_u16(),
            })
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

impl AlertSink for TelegramNotifier {
    /// Entrega o alerta ou o persiste na fila offline; nesse caso retorna `Ok(())`
    /// porque o alerta foi aceito e será reenviado por `drain_queue`.
    fn send(&self, alert: &Alert) -> AnyResult<()> {
        self.send_alert(alert)?;
        Ok(())
    }
}
