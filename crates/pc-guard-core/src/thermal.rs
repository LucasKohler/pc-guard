use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::ThermalConfig;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum FanComponent {
    Cpu,
    Gpu,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FanSample {
    pub id: String,
    pub component: FanComponent,
    pub rpm: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalSample {
    pub at: Duration,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub fans: Vec<FanSample>,
}

impl ThermalSample {
    pub fn new(
        at: Duration,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
        fans: Vec<FanSample>,
    ) -> Self {
        Self {
            at,
            cpu_temp_c,
            gpu_temp_c,
            fans,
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
    pub id: String,
    pub component: FanComponent,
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
    crit_since: Option<Duration>,
    last_recovered_at: Option<Duration>,
}

impl ComponentTracker {
    fn new() -> Self {
        Self {
            severity: ThermalSeverity::Normal,
            hot_since: None,
            crit_since: None,
            last_recovered_at: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct FanTracker {
    consecutive_cycles: u32,
    fault: bool,
    /// Header só entra na guarda de 0 RPM depois de ter sido visto girando.
    /// Placas-mãe expõem conectores vazios que o LibreHardwareMonitor lê como 0 RPM
    /// o tempo todo; tratá-los como falha dispara alerta falso acima de ~55 °C.
    seen_spinning: bool,
}

#[derive(Debug, Clone)]
pub struct ThermalEngine {
    config: ThermalConfig,
    cpu: ComponentTracker,
    gpu: ComponentTracker,
    fan_trackers: BTreeMap<String, FanTracker>,
}

impl ThermalEngine {
    pub fn new(config: ThermalConfig) -> Self {
        Self {
            config,
            cpu: ComponentTracker::new(),
            gpu: ComponentTracker::new(),
            fan_trackers: BTreeMap::new(),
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

        let required_cycles = self.config.fan_zero_rpm_cycles.max(1);
        let guard_temp_c = self.config.fan_zero_rpm_guard_temp_c;

        // Fan ausente na amostra interrompe a sequência de ciclos consecutivos.
        let present_ids: Vec<&str> = sample.fans.iter().map(|fan| fan.id.as_str()).collect();
        self.fan_trackers
            .retain(|id, _| present_ids.iter().any(|present| *present == id.as_str()));

        let mut fans = Vec::with_capacity(sample.fans.len());

        for fan in &sample.fans {
            let component_temp = match fan.component {
                FanComponent::Cpu => sample.cpu_temp_c,
                FanComponent::Gpu => sample.gpu_temp_c,
                FanComponent::System => match (sample.cpu_temp_c, sample.gpu_temp_c) {
                    (Some(cpu_temp), Some(gpu_temp)) => Some(cpu_temp.max(gpu_temp)),
                    (Some(cpu_temp), None) => Some(cpu_temp),
                    (None, Some(gpu_temp)) => Some(gpu_temp),
                    (None, None) => None,
                },
            };
            let above_guard = component_temp
                .map(|temp| temp >= guard_temp_c)
                .unwrap_or(false);

            let tracker = self.fan_trackers.entry(fan.id.clone()).or_default();
            if fan.rpm > 0 {
                tracker.seen_spinning = true;
            }
            let (zero_rpm, alert, cycles) = if fan.rpm == 0 && above_guard && tracker.seen_spinning
            {
                tracker.consecutive_cycles = tracker.consecutive_cycles.saturating_add(1);
                let detected = tracker.consecutive_cycles >= required_cycles;
                let alert = detected && !tracker.fault;
                tracker.fault = detected;
                (detected, alert, tracker.consecutive_cycles)
            } else {
                tracker.consecutive_cycles = 0;
                tracker.fault = false;
                (false, false, 0)
            };

            fans.push(FanEvaluation {
                id: fan.id.clone(),
                component: fan.component,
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
        tracker.crit_since = None;
        return ComponentEvaluation {
            severity: tracker.severity,
            event: None,
        };
    };

    let sustain = Duration::from_secs(config.sustain_secs);
    let mut event = None;
    match tracker.severity {
        ThermalSeverity::Normal => {
            if temp >= warn_c {
                let since = *tracker.hot_since.get_or_insert(at);
                if temp >= crit_c {
                    let _ = tracker.crit_since.get_or_insert(at);
                } else {
                    tracker.crit_since = None;
                }
                let sustained = at.saturating_sub(since) >= sustain;
                let cooldown_ok = match tracker.last_recovered_at {
                    Some(last) => {
                        at.saturating_sub(last) >= Duration::from_secs(config.cooldown_secs)
                    }
                    None => true,
                };
                if sustained && cooldown_ok {
                    tracker.hot_since = None;
                    let crit_sustained = temp >= crit_c
                        && tracker
                            .crit_since
                            .map(|crit_since| at.saturating_sub(crit_since) >= sustain)
                            .unwrap_or(false);
                    if crit_sustained {
                        tracker.severity = ThermalSeverity::Crit;
                        tracker.crit_since = None;
                        event = Some(ThermalEvent::Crit);
                    } else {
                        tracker.severity = ThermalSeverity::Warn;
                        if temp < crit_c {
                            tracker.crit_since = None;
                        }
                        event = Some(ThermalEvent::Warn);
                    }
                }
            } else {
                tracker.hot_since = None;
                tracker.crit_since = None;
            }
        }
        ThermalSeverity::Warn => {
            if temp >= crit_c {
                let crit_since = *tracker.crit_since.get_or_insert(at);
                if at.saturating_sub(crit_since) >= sustain {
                    tracker.severity = ThermalSeverity::Crit;
                    tracker.hot_since = None;
                    tracker.crit_since = None;
                    event = Some(ThermalEvent::Crit);
                }
            } else {
                tracker.crit_since = None;
                if temp <= warn_c - config.hysteresis_c {
                    tracker.severity = ThermalSeverity::Normal;
                    tracker.hot_since = None;
                    tracker.crit_since = None;
                    tracker.last_recovered_at = Some(at);
                    event = if config.notify_recovery {
                        Some(ThermalEvent::Recovered)
                    } else {
                        None
                    };
                }
            }
        }
        ThermalSeverity::Crit => {
            let normal_release = warn_c - config.hysteresis_c;
            let crit_release = crit_c - config.hysteresis_c;
            if temp <= normal_release {
                tracker.severity = ThermalSeverity::Normal;
                tracker.hot_since = None;
                tracker.crit_since = None;
                tracker.last_recovered_at = Some(at);
                event = if config.notify_recovery {
                    Some(ThermalEvent::Recovered)
                } else {
                    None
                };
            } else if temp <= crit_release {
                tracker.severity = ThermalSeverity::Warn;
                tracker.hot_since = None;
                tracker.crit_since = None;
            }
        }
    }

    ComponentEvaluation {
        severity: tracker.severity,
        event,
    }
}
