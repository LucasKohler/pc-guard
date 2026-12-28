use std::fmt;
use std::fs;

use pc_guard_core::config::TelegramConfig;
use serde::Deserialize;

use crate::error::NotifyError;

#[derive(Clone, PartialEq, Eq)]
pub struct TelegramCredentials {
    bot_token: String,
    chat_id: String,
}

impl TelegramCredentials {
    pub fn new(bot_token: impl Into<String>, chat_id: impl Into<String>) -> Self {
        Self {
            bot_token: bot_token.into(),
            chat_id: chat_id.into(),
        }
    }

    pub fn bot_token(&self) -> &str {
        &self.bot_token
    }

    pub fn chat_id(&self) -> &str {
        &self.chat_id
    }
}

impl fmt::Debug for TelegramCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramCredentials")
            .field("bot_token", &"<redacted>")
            .field("chat_id", &self.chat_id)
            .finish()
    }
}

#[derive(Debug, Default, Deserialize)]
struct TelegramSecretsSection {
    #[serde(default, alias = "token")]
    bot_token: Option<String>,
    #[serde(default)]
    chat_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SecretsFile {
    #[serde(default, alias = "token")]
    bot_token: Option<String>,
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    telegram: Option<TelegramSecretsSection>,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn env_non_empty(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    non_empty(std::env::var(name).ok())
}

fn load_secrets_file(path: &str) -> Result<Option<SecretsFile>, NotifyError> {
    if path.trim().is_empty() {
        return Ok(None);
    }
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(NotifyError::Secrets(
                "não foi possível ler o arquivo de segredos".to_string(),
            ))
        }
    };
    let parsed: SecretsFile = toml::from_str(&raw).map_err(|_| {
        NotifyError::Secrets("conteúdo TOML inválido no arquivo de segredos".to_string())
    })?;
    Ok(Some(parsed))
}

pub fn resolve_credentials(config: &TelegramConfig) -> Result<TelegramCredentials, NotifyError> {
    let mut bot_token = env_non_empty(&config.bot_token_env);
    let mut chat_id = env_non_empty(&config.chat_id_env);

    if bot_token.is_none() || chat_id.is_none() {
        if let Some(secrets) = load_secrets_file(&config.secrets_file)? {
            let nested = secrets.telegram.unwrap_or_default();
            let file_token = non_empty(secrets.bot_token).or_else(|| non_empty(nested.bot_token));
            let file_chat = non_empty(secrets.chat_id).or_else(|| non_empty(nested.chat_id));
            if bot_token.is_none() {
                bot_token = file_token;
            }
            if chat_id.is_none() {
                chat_id = file_chat;
            }
        }
    }

    match (bot_token, chat_id) {
        (Some(bot_token), Some(chat_id)) => Ok(TelegramCredentials::new(bot_token, chat_id)),
        (token, chat) => {
            let mut missing = Vec::new();
            if token.is_none() {
                missing.push("bot_token");
            }
            if chat.is_none() {
                missing.push("chat_id");
            }
            Err(NotifyError::MissingCredential(missing.join(", ")))
        }
    }
}
