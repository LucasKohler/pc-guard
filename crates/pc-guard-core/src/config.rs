use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::modes::{DiscordMuteConfig, ModesConfig, ParsecConfig};

pub const STARTER_PROFILES: [&str; 2] = ["trabalho", "jogo"];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("TOML inválido: {0}")]
    InvalidToml(String),
    #[error("refresh_hz inválido: {0} (deve ser maior que zero)")]
    InvalidRefreshHz(u32),
    #[error("valor inválido: {0}")]
    InvalidValue(String),
    #[error("erro de I/O: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GeneralConfig {
    pub log_level: String,
    pub start_minimized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub bot_token_env: String,
    pub chat_id_env: String,
    pub secrets_file: String,
    pub max_retries: u32,
    pub base_backoff_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PowerConfig {
    pub enabled: bool,
    pub poll_interval_secs: u64,
    pub event_ids: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThermalConfig {
    pub refresh_hz: u32,
    pub cpu_warn_c: f32,
    pub cpu_crit_c: f32,
    pub gpu_warn_c: f32,
    pub gpu_crit_c: f32,
    pub hysteresis_c: f32,
    pub sustain_secs: u64,
    pub cooldown_secs: u64,
    pub fan_zero_rpm_guard_temp_c: f32,
    pub fan_zero_rpm_cycles: u32,
    pub notify_recovery: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplayTarget {
    pub name: String,
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppLaunch {
    pub name: String,
    pub executable: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileConfig {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub power_plan: Option<String>,
    #[serde(default)]
    pub displays: Vec<DisplayTarget>,
    #[serde(default)]
    pub launch_apps: Vec<AppLaunch>,
    #[serde(default)]
    pub close_apps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    pub general: GeneralConfig,
    pub telegram: TelegramConfig,
    pub power: PowerConfig,
    pub thermal: ThermalConfig,
    pub profiles: BTreeMap<String, ProfileConfig>,
    #[serde(default)]
    pub modes: ModesConfig,
    #[serde(default)]
    pub parsec: ParsecConfig,
    #[serde(default)]
    pub discord_mute: DiscordMuteConfig,
}

impl AppConfig {
    pub fn default_starter() -> Self {
        let mut profiles = BTreeMap::new();

        profiles.insert(
            "trabalho".to_string(),
            ProfileConfig {
                description: "Modo trabalho: religa o setup de IA, Docker, Hindsight e QMD"
                    .to_string(),
                power_plan: None,
                displays: vec![],
                launch_apps: vec![],
                close_apps: vec![],
            },
        );

        profiles.insert(
            "jogo".to_string(),
            ProfileConfig {
                description: "Modo jogo: fecha o setup de IA e desliga Docker/Hindsight/WSL"
                    .to_string(),
                power_plan: None,
                displays: vec![],
                launch_apps: vec![],
                close_apps: vec![],
            },
        );

        Self {
            general: GeneralConfig {
                log_level: "info".to_string(),
                start_minimized: false,
            },
            telegram: TelegramConfig {
                enabled: false,
                bot_token_env: "PC_GUARD_TELEGRAM_TOKEN".to_string(),
                chat_id_env: "PC_GUARD_TELEGRAM_CHAT_ID".to_string(),
                secrets_file: "secrets.toml".to_string(),
                max_retries: 3,
                base_backoff_secs: 2,
            },
            power: PowerConfig {
                enabled: true,
                poll_interval_secs: 5,
                event_ids: vec![41, 6008],
            },
            thermal: ThermalConfig {
                refresh_hz: 2,
                cpu_warn_c: 80.0,
                cpu_crit_c: 95.0,
                gpu_warn_c: 75.0,
                gpu_crit_c: 88.0,
                hysteresis_c: 5.0,
                sustain_secs: 10,
                cooldown_secs: 60,
                fan_zero_rpm_guard_temp_c: 55.0,
                fan_zero_rpm_cycles: 3,
                notify_recovery: true,
            },
            profiles,
            modes: ModesConfig::kohler_defaults(),
            parsec: ParsecConfig::default(),
            discord_mute: DiscordMuteConfig::default(),
        }
    }

    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let mut config: AppConfig =
            toml::from_str(input).map_err(|err| ConfigError::InvalidToml(err.to_string()))?;
        config.migrate_legacy_parsec_profile();
        config.validate()?;
        Ok(config)
    }

    /// `[profiles.parsec]` vinha das configs antigas. Parsec é overlay de
    /// monitor, não perfil: a entrada é ignorada para a carga não falhar.
    fn migrate_legacy_parsec_profile(&mut self) {
        if self.profiles.remove("parsec").is_some() {
            eprintln!(
                "pc-guard: ignorando [profiles.parsec]; Parsec é um ajuste automático de monitor, não um perfil"
            );
        }
    }

    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        toml::to_string(self).map_err(|err| ConfigError::InvalidValue(err.to_string()))
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.thermal.refresh_hz == 0 {
            return Err(ConfigError::InvalidRefreshHz(0));
        }

        let thermal = &self.thermal;
        for (name, value) in [
            ("cpu_warn_c", thermal.cpu_warn_c),
            ("cpu_crit_c", thermal.cpu_crit_c),
            ("gpu_warn_c", thermal.gpu_warn_c),
            ("gpu_crit_c", thermal.gpu_crit_c),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(ConfigError::InvalidValue(format!(
                    "thermal.{name} deve ser finito e maior que zero"
                )));
            }
        }
        if thermal.cpu_crit_c <= thermal.cpu_warn_c {
            return Err(ConfigError::InvalidValue(
                "thermal.cpu_crit_c deve ser maior que cpu_warn_c".to_string(),
            ));
        }
        if thermal.gpu_crit_c <= thermal.gpu_warn_c {
            return Err(ConfigError::InvalidValue(
                "thermal.gpu_crit_c deve ser maior que gpu_warn_c".to_string(),
            ));
        }
        if !thermal.hysteresis_c.is_finite() || thermal.hysteresis_c < 0.0 {
            return Err(ConfigError::InvalidValue(
                "thermal.hysteresis_c deve ser finito e não negativo".to_string(),
            ));
        }
        if !thermal.fan_zero_rpm_guard_temp_c.is_finite() {
            return Err(ConfigError::InvalidValue(
                "thermal.fan_zero_rpm_guard_temp_c deve ser finito".to_string(),
            ));
        }
        if thermal.fan_zero_rpm_cycles == 0 {
            return Err(ConfigError::InvalidValue(
                "thermal.fan_zero_rpm_cycles deve ser maior que zero".to_string(),
            ));
        }

        if let Some(login_mode) = &self.modes.login_mode {
            let normalized = login_mode.trim().to_ascii_lowercase();
            if !normalized.is_empty() && normalized != "jogo" && normalized != "trabalho" {
                return Err(ConfigError::InvalidValue(
                    "modes.login_mode deve ser 'jogo', 'trabalho' ou omitido".to_string(),
                ));
            }
        }
        if self.modes.close_timeout_secs == 0 {
            return Err(ConfigError::InvalidValue(
                "modes.close_timeout_secs deve ser maior que zero".to_string(),
            ));
        }
        if self.modes.enabled {
            let mut seen = std::collections::BTreeSet::new();
            for piece in &self.modes.pieces {
                if piece.id.trim().is_empty() {
                    return Err(ConfigError::InvalidValue(
                        "modes.pieces[].id não pode ser vazio".to_string(),
                    ));
                }
                if !seen.insert(piece.id.clone()) {
                    return Err(ConfigError::InvalidValue(format!(
                        "modes.pieces id duplicado: {}",
                        piece.id
                    )));
                }
            }
        }
        if self.parsec.enabled {
            if self.parsec.monitor.trim().is_empty() {
                return Err(ConfigError::InvalidValue(
                    "parsec.monitor não pode ser vazio".to_string(),
                ));
            }
            if self.parsec.mode.is_blank() {
                return Err(ConfigError::InvalidValue(
                    "parsec.mode precisa de largura, altura e Hz maiores que zero".to_string(),
                ));
            }
            if self.parsec.fallback.is_blank() {
                return Err(ConfigError::InvalidValue(
                    "parsec.fallback precisa de largura, altura e Hz maiores que zero".to_string(),
                ));
            }
            if self.parsec.poll_interval_secs == 0 {
                return Err(ConfigError::InvalidValue(
                    "parsec.poll_interval_secs deve ser maior que zero".to_string(),
                ));
            }
        }
        if self.discord_mute.enabled {
            if self.discord_mute.key.trim().is_empty() {
                return Err(ConfigError::InvalidValue(
                    "discord_mute.key não pode ser vazio".to_string(),
                ));
            }
            if self.discord_mute.poll_interval_ms == 0 {
                return Err(ConfigError::InvalidValue(
                    "discord_mute.poll_interval_ms deve ser maior que zero".to_string(),
                ));
            }
            for app in &self.discord_mute.apps {
                if app.name.trim().is_empty() || app.pattern.trim().is_empty() {
                    return Err(ConfigError::InvalidValue(
                        "discord_mute.apps exige name e pattern".to_string(),
                    ));
                }
            }
        }

        for (name, profile) in &self.profiles {
            if let Some(power_plan) = &profile.power_plan {
                if power_plan.trim().is_empty() {
                    return Err(ConfigError::InvalidValue(format!(
                        "power_plan do perfil '{name}' não pode ser vazio"
                    )));
                }
            }
            for display in &profile.displays {
                if display.device.trim().is_empty() {
                    return Err(ConfigError::InvalidValue(format!(
                        "display '{}' do perfil '{name}' tem device vazio",
                        display.name
                    )));
                }
                if display.refresh_hz == 0 {
                    return Err(ConfigError::InvalidRefreshHz(0));
                }
                if display.width == 0 || display.height == 0 {
                    return Err(ConfigError::InvalidValue(format!(
                        "display '{}' do perfil '{name}' tem dimensão zero",
                        display.name
                    )));
                }
            }
        }

        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|err| ConfigError::Io(err.to_string()))?;
        Self::from_toml_str(&raw)
    }
}
