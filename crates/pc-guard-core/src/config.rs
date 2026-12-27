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
    pub bot_token: String,
    pub chat_id: String,
    pub timeout_secs: u64,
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
    pub high_temp_celsius: f32,
    pub hysteresis_celsius: f32,
    pub sustain_secs: u64,
    pub cooldown_secs: u64,
    pub recovery_enabled: bool,
    pub fan_zero_rpm_guard_celsius: f32,
    pub fan_zero_rpm_cycles: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorConfig {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileConfig {
    pub description: String,
    pub monitors: Vec<MonitorConfig>,
    pub power_plan: String,
    pub apps: Vec<String>,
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
                monitors: vec![MonitorConfig {
                    name: "Principal".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 120,
                }],
                power_plan: "Equilibrado".to_string(),
                apps: vec![
                    "outlook".to_string(),
                    "teams".to_string(),
                    "excel".to_string(),
                ],
            },
        );

        profiles.insert(
            "dev-pessoal".to_string(),
            ProfileConfig {
                description: "Desenvolvimento pessoal".to_string(),
                monitors: vec![MonitorConfig {
                    name: "Principal".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 144,
                }],
                power_plan: "Alto desempenho".to_string(),
                apps: vec!["code".to_string(), "terminal".to_string()],
            },
        );

        profiles.insert(
            "jogo".to_string(),
            ProfileConfig {
                description: "Sessão de jogos".to_string(),
                monitors: vec![MonitorConfig {
                    name: "Principal".to_string(),
                    width: 2560,
                    height: 1440,
                    refresh_hz: 144,
                }],
                power_plan: "Alto desempenho".to_string(),
                apps: vec!["steam".to_string()],
            },
        );

        profiles.insert(
            "parsec".to_string(),
            ProfileConfig {
                description: "Acesso remoto via Parsec".to_string(),
                monitors: vec![MonitorConfig {
                    name: "Virtual".to_string(),
                    width: 1920,
                    height: 1080,
                    refresh_hz: 60,
                }],
                power_plan: "Alto desempenho".to_string(),
                apps: vec!["parsec".to_string()],
            },
        );

        Self {
            general: GeneralConfig {
                log_level: "info".to_string(),
                start_minimized: false,
            },
            telegram: TelegramConfig {
                enabled: false,
                bot_token: String::new(),
                chat_id: String::new(),
                timeout_secs: 10,
            },
            power: PowerConfig {
                enabled: true,
                poll_interval_secs: 5,
                event_ids: vec![41, 6008],
            },
            thermal: ThermalConfig {
                refresh_hz: 2,
                high_temp_celsius: 80.0,
                hysteresis_celsius: 5.0,
                sustain_secs: 10,
                cooldown_secs: 60,
                recovery_enabled: true,
                fan_zero_rpm_guard_celsius: 55.0,
                fan_zero_rpm_cycles: 3,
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
        if !self.thermal.high_temp_celsius.is_finite() || self.thermal.high_temp_celsius <= 0.0 {
            return Err(ConfigError::InvalidValue(
                "thermal.high_temp_celsius deve ser finito e maior que zero".to_string(),
            ));
        }
        if !self.thermal.hysteresis_celsius.is_finite() || self.thermal.hysteresis_celsius < 0.0 {
            return Err(ConfigError::InvalidValue(
                "thermal.hysteresis_celsius deve ser finito e não negativo".to_string(),
            ));
        }
        if !self.thermal.fan_zero_rpm_guard_celsius.is_finite() {
            return Err(ConfigError::InvalidValue(
                "thermal.fan_zero_rpm_guard_celsius deve ser finito".to_string(),
            ));
        }
        if self.thermal.fan_zero_rpm_cycles == 0 {
            return Err(ConfigError::InvalidValue(
                "thermal.fan_zero_rpm_cycles deve ser maior que zero".to_string(),
            ));
        }

        for (name, profile) in &self.profiles {
            for monitor in &profile.monitors {
                if monitor.refresh_hz == 0 {
                    return Err(ConfigError::InvalidRefreshHz(0));
                }
                if monitor.width == 0 || monitor.height == 0 {
                    return Err(ConfigError::InvalidValue(format!(
                        "monitor '{}' do perfil '{name}' tem dimensão zero",
                        monitor.name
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
