use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use pc_guard_core::config::AppConfig;
use pc_guard_core::ports::{Alert, AlertSink};
use pc_guard_notify::TelegramNotifier;

use crate::daemon::AlertSinkFactory;

/// Sink usado quando o Telegram está desabilitado na configuração.
pub struct LogAlertSink;

impl AlertSink for LogAlertSink {
    fn send(&self, alert: &Alert) -> Result<()> {
        tracing::info!(
            title = %alert.title,
            message = %alert.message,
            "alerta gerado (Telegram desabilitado na configuração)"
        );
        Ok(())
    }
}

/// Constrói o sink real a partir da configuração: Telegram quando habilitado,
/// log local quando desabilitado.
pub struct SystemAlertSinkFactory {
    queue_path: PathBuf,
}

impl SystemAlertSinkFactory {
    pub fn new(queue_path: impl Into<PathBuf>) -> Self {
        Self {
            queue_path: queue_path.into(),
        }
    }
}

impl AlertSinkFactory for SystemAlertSinkFactory {
    fn build(&self, config: &AppConfig) -> Result<Arc<dyn AlertSink>> {
        if config.telegram.enabled {
            let notifier =
                TelegramNotifier::from_config(&config.telegram, &self.queue_path).context(
                    "falha ao configurar notificador Telegram (verifique credenciais e secrets)",
                )?;
            Ok(Arc::new(notifier))
        } else {
            Ok(Arc::new(LogAlertSink))
        }
    }
}
