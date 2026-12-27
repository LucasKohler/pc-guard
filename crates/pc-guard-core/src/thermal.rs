use std::time::Duration;

use crate::config::ThermalConfig;

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalSample {
    pub at: Duration,
    pub temperature_c: f32,
    pub fan_rpms: Vec<u32>,
}

impl ThermalSample {
    pub fn new(at: Duration, temperature_c: f32, fan_rpms: Vec<u32>) -> Self {
        Self {
            at,
            temperature_c,
            fan_rpms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalMode {
    Normal,
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalTransition {
    Activated,
    Deactivated,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalEvaluation {
    pub mode: ThermalMode,
    pub transition: Option<ThermalTransition>,
    pub fan_zero_rpm: bool,
    pub fan_zero_rpm_alert: bool,
    pub fan_zero_rpm_cycles: u32,
}

#[derive(Debug, Clone)]
pub struct ThermalEngine {
    config: ThermalConfig,
    mode: ThermalMode,
    hot_since: Option<Duration>,
    last_deactivated_at: Option<Duration>,
    fan_zero_rpm_cycles: u32,
    fan_zero_rpm_fault: bool,
}

impl ThermalEngine {
    pub fn new(config: ThermalConfig) -> Self {
        Self {
            config,
            mode: ThermalMode::Normal,
            hot_since: None,
            last_deactivated_at: None,
            fan_zero_rpm_cycles: 0,
            fan_zero_rpm_fault: false,
        }
    }

    pub fn config(&self) -> &ThermalConfig {
        &self.config
    }

    pub fn mode(&self) -> ThermalMode {
        self.mode
    }

    pub fn evaluate(&mut self, sample: &ThermalSample) -> ThermalEvaluation {
        let all_fans_stopped = !sample.fan_rpms.is_empty()
            && sample.fan_rpms.iter().all(|&rpm| rpm == 0);
        let above_fan_guard = sample.temperature_c >= self.config.fan_zero_rpm_guard_celsius;

        let (fan_zero_rpm, fan_zero_rpm_alert) = if all_fans_stopped && above_fan_guard {
            self.fan_zero_rpm_cycles = self.fan_zero_rpm_cycles.saturating_add(1);
            let required = self.config.fan_zero_rpm_cycles.max(1);
            let detected = self.fan_zero_rpm_cycles >= required;
            let alert = detected && !self.fan_zero_rpm_fault;
            self.fan_zero_rpm_fault = detected;
            (detected, alert)
        } else {
            self.fan_zero_rpm_cycles = 0;
            self.fan_zero_rpm_fault = false;
            (false, false)
        };

        let mut transition = None;
        match self.mode {
            ThermalMode::Normal => {
                if sample.temperature_c >= self.config.high_temp_celsius {
                    let since = *self.hot_since.get_or_insert(sample.at);
                    let sustained = sample.at.saturating_sub(since)
                        >= Duration::from_secs(self.config.sustain_secs);
                    let cooldown_ok = match self.last_deactivated_at {
                        Some(last) => {
                            sample.at.saturating_sub(last)
                                >= Duration::from_secs(self.config.cooldown_secs)
                        }
                        None => true,
                    };
                    if sustained && cooldown_ok {
                        self.mode = ThermalMode::Active;
                        self.hot_since = None;
                        transition = Some(ThermalTransition::Activated);
                    }
                } else {
                    self.hot_since = None;
                }
            }
            ThermalMode::Active => {
                let release_threshold =
                    self.config.high_temp_celsius - self.config.hysteresis_celsius;
                if sample.temperature_c <= release_threshold && self.config.recovery_enabled {
                    self.mode = ThermalMode::Normal;
                    self.last_deactivated_at = Some(sample.at);
                    self.hot_since = None;
                    transition = Some(ThermalTransition::Deactivated);
                }
            }
        }

        ThermalEvaluation {
            mode: self.mode,
            transition,
            fan_zero_rpm,
            fan_zero_rpm_alert,
            fan_zero_rpm_cycles: self.fan_zero_rpm_cycles,
        }
    }
}
