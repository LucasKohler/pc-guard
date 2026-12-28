use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use pc_guard_core::config::AppConfig;
use pc_guard_core::ports::{Alert, AlertSink};
use pc_guard_notify::{NotifyError, TelegramNotifier};

use crate::daemon::AlertSinkFactory;

/// Sink de alertas com operações opcionais de gestão da fila offline e
/// introspecção do estado de degradação.
pub trait ManagedAlertSink: AlertSink + Send + Sync {
    /// Tenta entregar os alertas pendentes na fila offline e retorna quantos
    /// foram entregues nesta drenagem.
    fn drain_queue(&self) -> Result<usize> {
        Ok(0)
    }

    /// Quantidade atual de alertas pendentes na fila offline.
    fn pending_alerts(&self) -> usize {
        0
    }

    /// Motivo do modo degradado, quando o sink caiu para log local.
    fn degraded_reason(&self) -> Option<String> {
        None
    }
}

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

impl ManagedAlertSink for LogAlertSink {}

/// Sink de log local usado quando o Telegram foi habilitado na configuração,
/// mas não pôde ser inicializado (por exemplo, credenciais ausentes no
/// ambiente do serviço). Mantém IPC e monitoramento ativos.
pub struct DegradedTelegramSink {
    reason: &'static str,
}

impl AlertSink for DegradedTelegramSink {
    fn send(&self, alert: &Alert) -> Result<()> {
        tracing::warn!(
            title = %alert.title,
            message = %alert.message,
            reason = self.reason,
            "alerta registrado apenas no log local; Telegram degradado"
        );
        Ok(())
    }
}

impl ManagedAlertSink for DegradedTelegramSink {
    fn degraded_reason(&self) -> Option<String> {
        Some(self.reason.to_string())
    }
}

/// Envolve o `TelegramNotifier` para expor drenagem e tamanho da fila offline.
pub struct TelegramManagedSink {
    notifier: TelegramNotifier,
    queue_path: PathBuf,
}

impl TelegramManagedSink {
    pub fn new(notifier: TelegramNotifier, queue_path: impl Into<PathBuf>) -> Self {
        Self {
            notifier,
            queue_path: queue_path.into(),
        }
    }
}

impl AlertSink for TelegramManagedSink {
    fn send(&self, alert: &Alert) -> Result<()> {
        self.notifier.send(alert)
    }
}

impl ManagedAlertSink for TelegramManagedSink {
    fn drain_queue(&self) -> Result<usize> {
        let report = self.notifier.drain_queue()?;
        Ok(report.delivered)
    }

    fn pending_alerts(&self) -> usize {
        pending_alerts_in_file(&self.queue_path)
    }
}

fn pending_alerts_in_file(path: &Path) -> usize {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return 0;
    };
    if raw.trim().is_empty() {
        return 0;
    }
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|value| value.as_array().map(Vec::len))
        .unwrap_or(0)
}

/// Constrói o sink real a partir da configuração: Telegram quando habilitado,
/// log local quando desabilitado ou degradado por falha na inicialização.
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
    fn build(&self, config: &AppConfig) -> Result<Arc<dyn ManagedAlertSink>> {
        if config.telegram.enabled {
            match TelegramNotifier::from_config(&config.telegram, &self.queue_path) {
                Ok(notifier) => Ok(Arc::new(TelegramManagedSink::new(
                    notifier,
                    self.queue_path.clone(),
                ))),
                Err(err) => {
                    let reason = telegram_degraded_reason(&err);
                    tracing::warn!(
                        reason,
                        "Telegram habilitado na configuração, mas indisponível; \
                         iniciando degradado com alertas apenas no log local"
                    );
                    Ok(Arc::new(DegradedTelegramSink { reason }))
                }
            }
        } else {
            Ok(Arc::new(LogAlertSink))
        }
    }
}

/// Resumo seguro da falha: nunca inclui credenciais nem conteúdo de segredos.
fn telegram_degraded_reason(err: &NotifyError) -> &'static str {
    match err {
        NotifyError::MissingCredential(_) => "credenciais do Telegram ausentes",
        NotifyError::Secrets(_) => "arquivo de segredos inválido ou ilegível",
        NotifyError::Client(_) => "falha ao criar cliente HTTP do Telegram",
        _ => "não foi possível inicializar o notificador Telegram",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_guard_notify::{NotifierSettings, TelegramCredentials};

    fn config_com_telegram_habilitado_sem_credenciais() -> AppConfig {
        let mut config = AppConfig::default_starter();
        config.telegram.enabled = true;
        // Nomes improváveis de existir no ambiente e arquivo de segredos vazio.
        config.telegram.bot_token_env =
            "PC_GUARD_TEST_TELEGRAM_TOKEN_AUSENTE_7F3A".to_string();
        config.telegram.chat_id_env =
            "PC_GUARD_TEST_TELEGRAM_CHAT_ID_AUSENTE_7F3A".to_string();
        config.telegram.secrets_file = String::new();
        config
    }

    #[test]
    fn system_factory_degrada_sem_credenciais_em_vez_de_falhar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let factory = SystemAlertSinkFactory::new(dir.path().join("alert-queue.json"));
        let config = config_com_telegram_habilitado_sem_credenciais();

        let sink = factory
            .build(&config)
            .expect("inicialização do daemon não deve falhar com Telegram sem credenciais");
        assert_eq!(
            sink.degraded_reason().as_deref(),
            Some("credenciais do Telegram ausentes")
        );
        sink.send(&Alert {
            title: "Teste".to_string(),
            message: "Alerta local degradado".to_string(),
        })
        .expect("sink degradado deve registrar localmente e retornar ok");
    }

    #[test]
    fn sink_telegram_inspeciona_tamanho_da_fila_offline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("alert-queue.json");
        std::fs::write(
            &queue_path,
            r#"[{"title":"A","message":"1"},{"title":"B","message":"2"}]"#,
        )
        .expect("escrever fila");
        let notifier = TelegramNotifier::new(
            TelegramCredentials::new("token", "chat"),
            NotifierSettings::new(&queue_path),
        )
        .expect("notifier");
        let sink = TelegramManagedSink::new(notifier, queue_path);

        assert_eq!(sink.pending_alerts(), 2);
        assert_eq!(sink.degraded_reason(), None);
    }
}
