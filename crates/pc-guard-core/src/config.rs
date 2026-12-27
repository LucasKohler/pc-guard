use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const STARTER_PROFILES: [&str; 4] = ["trabalho", "dev-pessoal", "jogo", "parsec"];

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
}

impl AppConfig {
    pub fn default_starter() -> Self {
        let mut profiles = BTreeMap::new();

        profiles.insert(
            "trabalho".to_string(),
            ProfileConfig {
                description: "Setup de trabalho".to_string(),
                power_plan: Some("Equilibrado".to_string()),
                displays: vec![DisplayTarget {
                    name: "Principal".to_string(),
                    device: "\\\\.\\DISPLAY1".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 120,
                }],
                launch_apps: vec![
                    AppLaunch {
                        name: "Outlook".to_string(),
                        executable: "outlook.exe".to_string(),
                        args: vec![],
                    },
                    AppLaunch {
                        name: "Teams".to_string(),
                        executable: "teams.exe".to_string(),
                        args: vec![],
                    },
                ],
                close_apps: vec!["steam".to_string(), "discord".to_string()],
            },
        );

        profiles.insert(
            "dev-pessoal".to_string(),
            ProfileConfig {
                description: "Desenvolvimento pessoal".to_string(),
                power_plan: Some("Alto desempenho".to_string()),
                displays: vec![DisplayTarget {
                    name: "Principal".to_string(),
                    device: "\\\\.\\DISPLAY1".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 144,
                }],
                launch_apps: vec![
                    AppLaunch {
                        name: "VS Code".to_string(),
                        executable: "code".to_string(),
                        args: vec![],
                    },
                    AppLaunch {
                        name: "Terminal".to_string(),
                        executable: "wt.exe".to_string(),
                        args: vec![],
                    },
                ],
                close_apps: vec!["steam".to_string()],
            },
        );

        profiles.insert(
            "jogo".to_string(),
            ProfileConfig {
                description: "Sessão de jogos".to_string(),
                power_plan: Some("Alto desempenho".to_string()),
                displays: vec![DisplayTarget {
                    name: "Principal".to_string(),
                    device: "\\\\.\\DISPLAY1".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 144,
                }],
                launch_apps: vec![AppLaunch {
                    name: "Steam".to_string(),
                    executable: "steam.exe".to_string(),
                    args: vec![],
                }],
                close_apps: vec!["outlook".to_string(), "teams".to_string()],
            },
        );

        profiles.insert(
            "parsec".to_string(),
            ProfileConfig {
                description: "Acesso remoto via Parsec".to_string(),
                power_plan: Some("Alto desempenho".to_string()),
                displays: vec![DisplayTarget {
                    name: "Virtual".to_string(),
                    device: "\\\\.\\DISPLAY1".to_string(),
                    width: 1920,
                    height: 1080,
                    refresh_hz: 60,
                }],
                launch_apps: vec![AppLaunch {
                    name: "Parsec".to_string(),
                    executable: "parsec.exe".to_string(),
                    args: vec![],
                }],
                close_apps: vec!["steam".to_string()],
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
        }
    }

    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let config: AppConfig =
            toml::from_str(input).map_err(|err| ConfigError::InvalidToml(err.to_string()))?;
        config.validate()?;
        Ok(config)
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
