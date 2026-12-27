use std::time::Duration;

use crate::config::ThermalConfig;

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalSample {
    pub at: Duration,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub fan_rpms: Vec<u32>,
}

impl ThermalSample {
    pub fn new(
        at: Duration,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
        fan_rpms: Vec<u32>,
    ) -> Self {
        Self {
            at,
            cpu_temp_c,
            gpu_temp_c,
            fan_rpms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalSeverity {
    Normal,
    Warn,
    Crit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalEvent {
    Warn,
    Crit,
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentEvaluation {
    pub severity: ThermalSeverity,
    pub event: Option<ThermalEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanEvaluation {
    pub index: usize,
    pub zero_rpm: bool,
    pub alert: bool,
    pub consecutive_cycles: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalEvaluation {
    pub cpu: ComponentEvaluation,
    pub gpu: ComponentEvaluation,
    pub fans: Vec<FanEvaluation>,
}

#[derive(Debug, Clone)]
struct ComponentTracker {
    severity: ThermalSeverity,
    hot_since: Option<Duration>,
    last_recovered_at: Option<Duration>,
}

impl ComponentTracker {
    fn new() -> Self {
        Self {
            severity: ThermalSeverity::Normal,
            hot_since: None,
            last_recovered_at: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThermalEngine {
    config: ThermalConfig,
    cpu: ComponentTracker,
    gpu: ComponentTracker,
    fan_zero_rpm_cycles: Vec<u32>,
    fan_zero_rpm_faults: Vec<bool>,
}

impl ThermalEngine {
    pub fn new(config: ThermalConfig) -> Self {
        Self {
            config,
            cpu: ComponentTracker::new(),
            gpu: ComponentTracker::new(),
            fan_zero_rpm_cycles: Vec::new(),
            fan_zero_rpm_faults: Vec::new(),
        }
    }

    pub fn config(&self) -> &ThermalConfig {
        &self.config
    }

    pub fn evaluate(&mut self, sample: &ThermalSample) -> ThermalEvaluation {
        let cpu = evaluate_component(
            &mut self.cpu,
            sample.at,
            sample.cpu_temp_c,
            self.config.cpu_warn_c,
            self.config.cpu_crit_c,
            &self.config,
        );
        let gpu = evaluate_component(
            &mut self.gpu,
            sample.at,
            sample.gpu_temp_c,
            self.config.gpu_warn_c,
            self.config.gpu_crit_c,
            &self.config,
        );

        let max_temp = match (sample.cpu_temp_c, sample.gpu_temp_c) {
            (Some(cpu_temp), Some(gpu_temp)) => Some(cpu_temp.max(gpu_temp)),
            (Some(cpu_temp), None) => Some(cpu_temp),
            (None, Some(gpu_temp)) => Some(gpu_temp),
            (None, None) => None,
        };
        let above_guard = max_temp
            .map(|temp| temp >= self.config.fan_zero_rpm_guard_temp_c)
            .unwrap_or(false);

        let fan_count = sample.fan_rpms.len();
        if self.fan_zero_rpm_cycles.len() < fan_count {
            self.fan_zero_rpm_cycles.resize(fan_count, 0);
            self.fan_zero_rpm_faults.resize(fan_count, false);
        } else if self.fan_zero_rpm_cycles.len() > fan_count {
            self.fan_zero_rpm_cycles.truncate(fan_count);
            self.fan_zero_rpm_faults.truncate(fan_count);
        }

        let required_cycles = self.config.fan_zero_rpm_cycles.max(1);
        let mut fans = Vec::with_capacity(fan_count);
        for (index, &rpm) in sample.fan_rpms.iter().enumerate() {
            let (zero_rpm, alert, cycles) = if rpm == 0 && above_guard {
                let cycles = self.fan_zero_rpm_cycles[index].saturating_add(1);
                self.fan_zero_rpm_cycles[index] = cycles;
                let detected = cycles >= required_cycles;
                let alert = detected && !self.fan_zero_rpm_faults[index];
                self.fan_zero_rpm_faults[index] = detected;
                (detected, alert, cycles)
            } else {
                self.fan_zero_rpm_cycles[index] = 0;
                self.fan_zero_rpm_faults[index] = false;
                (false, false, 0)
            };
            fans.push(FanEvaluation {
                index,
                zero_rpm,
                alert,
                consecutive_cycles: cycles,
            });
        }

        ThermalEvaluation { cpu, gpu, fans }
    }
}

fn evaluate_component(
    tracker: &mut ComponentTracker,
    at: Duration,
    temp: Option<f32>,
    warn_c: f32,
    crit_c: f32,
    config: &ThermalConfig,
) -> ComponentEvaluation {
    let Some(temp) = temp else {
        tracker.hot_since = None;
        return ComponentEvaluation {
            severity: tracker.severity,
            event: None,
        };
    };

    let mut event = None;
    match tracker.severity {
        ThermalSeverity::Normal => {
            if temp >= warn_c {
                let since = *tracker.hot_since.get_or_insert(at);
                let sustained = at.saturating_sub(since) >= Duration::from_secs(config.sustain_secs);
                let cooldown_ok = match tracker.last_recovered_at {
                    Some(last) => {
                        at.saturating_sub(last) >= Duration::from_secs(config.cooldown_secs)
                    }
                    None => true,
                };
                if sustained && cooldown_ok {
                    tracker.hot_since = None;
                    if temp >= crit_c {
                        tracker.severity = ThermalSeverity::Crit;
                        event = Some(ThermalEvent::Crit);
                    } else {
                        tracker.severity = ThermalSeverity::Warn;
                        event = Some(ThermalEvent::Warn);
                    }
                }
            } else {
                tracker.hot_since = None;
            }
        }
        ThermalSeverity::Warn => {
            if temp >= crit_c {
                tracker.severity = ThermalSeverity::Crit;
                tracker.hot_since = None;
                event = Some(ThermalEvent::Crit);
            } else if temp <= warn_c - config.hysteresis_c {
                tracker.severity = ThermalSeverity::Normal;
                tracker.hot_since = None;
                tracker.last_recovered_at = Some(at);
                event = if config.notify_recovery {
                    Some(ThermalEvent::Recovered)
                } else {
                    None
                };
            }
        }
        ThermalSeverity::Crit => {
            let normal_release = warn_c - config.hysteresis_c;
            let crit_release = crit_c - config.hysteresis_c;
            if temp <= normal_release {
                tracker.severity = ThermalSeverity::Normal;
                tracker.hot_since = None;
                tracker.last_recovered_at = Some(at);
                event = if config.notify_recovery {
                    Some(ThermalEvent::Recovered)
                } else {
                    None
                };
            } else if temp <= crit_release {
                tracker.severity = ThermalSeverity::Warn;
                tracker.hot_since = None;
            }
        }
    }

    ComponentEvaluation {
        severity: tracker.severity,
        event,
    }
}
