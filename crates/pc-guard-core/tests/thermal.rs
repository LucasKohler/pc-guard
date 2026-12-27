use std::time::Duration;

use pc_guard_core::config::ThermalConfig;
use pc_guard_core::thermal::{
    ThermalEngine, ThermalEvent, ThermalSample, ThermalSeverity,
};

fn config() -> ThermalConfig {
    ThermalConfig {
        refresh_hz: 2,
        cpu_warn_c: 80.0,
        cpu_crit_c: 95.0,
        gpu_warn_c: 70.0,
        gpu_crit_c: 85.0,
        hysteresis_c: 5.0,
        sustain_secs: 4,
        cooldown_secs: 20,
        fan_zero_rpm_guard_temp_c: 55.0,
        fan_zero_rpm_cycles: 3,
        notify_recovery: true,
    }
}

fn sample(secs: u64, cpu: Option<f32>, gpu: Option<f32>, rpms: &[u32]) -> ThermalSample {
    ThermalSample::new(Duration::from_secs(secs), cpu, gpu, rpms.to_vec())
}

#[test]
fn cpu_and_gpu_are_evaluated_separately_with_independent_sustain() {
    let mut engine = ThermalEngine::new(config());

    // CPU quente, GPU fria: CPU entra em Warn após sustain; GPU segue Normal.
    let r0 = engine.evaluate(&sample(0, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(r0.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r0.cpu.event, None);
    assert_eq!(r0.gpu.severity, ThermalSeverity::Normal);
    assert_eq!(r0.gpu.event, None);

    let r2 = engine.evaluate(&sample(2, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(r2.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r2.cpu.event, None);

    let r4 = engine.evaluate(&sample(4, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(r4.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(r4.cpu.event, Some(ThermalEvent::Warn));
    assert_eq!(r4.gpu.severity, ThermalSeverity::Normal);
    assert_eq!(r4.gpu.event, None);
}

#[test]
fn gpu_uses_its_own_warn_and_crit_thresholds() {
    let mut engine = ThermalEngine::new(config());

    let r0 = engine.evaluate(&sample(0, Some(40.0), Some(72.0), &[1200, 1200]));
    assert_eq!(r0.gpu.severity, ThermalSeverity::Normal);

    let r4 = engine.evaluate(&sample(4, Some(40.0), Some(72.0), &[1200, 1200]));
    assert_eq!(r4.gpu.severity, ThermalSeverity::Warn);
    assert_eq!(r4.gpu.event, Some(ThermalEvent::Warn));
    assert_eq!(r4.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r4.cpu.event, None);

    let r5 = engine.evaluate(&sample(5, Some(40.0), Some(86.0), &[1200, 1200]));
    assert_eq!(r5.gpu.severity, ThermalSeverity::Crit);
    assert_eq!(r5.gpu.event, Some(ThermalEvent::Crit));
}

#[test]
fn warn_escalates_to_crit_even_when_already_in_warn() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), &[1200, 1200]));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(warn.cpu.event, Some(ThermalEvent::Warn));

    // Sem esperar novo sustain: já em Warn, ultrapassar o crítico escala para Crit.
    let crit = engine.evaluate(&sample(5, Some(96.0), Some(50.0), &[1200, 1200]));
    assert_eq!(crit.cpu.severity, ThermalSeverity::Crit);
    assert_eq!(crit.cpu.event, Some(ThermalEvent::Crit));
}

#[test]
fn hysteresis_keeps_warn_until_release_threshold_and_notifies_recovery() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), &[1200, 1200]));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);

    // 76 > 80 - 5 = 75: continua em Warn.
    let band = engine.evaluate(&sample(5, Some(76.0), Some(50.0), &[1200, 1200]));
    assert_eq!(band.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(band.cpu.event, None);

    let recovered = engine.evaluate(&sample(6, Some(75.0), Some(50.0), &[1200, 1200]));
    assert_eq!(recovered.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(recovered.cpu.event, Some(ThermalEvent::Recovered));
}

#[test]
fn notify_recovery_false_resets_state_silently_and_allows_new_alert_later() {
    let mut cfg = config();
    cfg.notify_recovery = false;
    let mut engine = ThermalEngine::new(cfg);

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), &[1200, 1200]));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);

    // Recupera sem emitir evento, mas o estado volta a Normal.
    let recovered = engine.evaluate(&sample(5, Some(75.0), Some(50.0), &[1200, 1200]));
    assert_eq!(recovered.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(recovered.cpu.event, None);

    // Depois do cooldown, novo episódio precisa disparar novo alerta.
    engine.evaluate(&sample(25, Some(85.0), Some(50.0), &[1200, 1200]));
    let again = engine.evaluate(&sample(29, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(again.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(again.cpu.event, Some(ThermalEvent::Warn));
}

#[test]
fn cooldown_blocks_reactivation_until_elapsed() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), &[1200, 1200]));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(warn.cpu.event, Some(ThermalEvent::Warn));

    // Recupera em t=5; cooldown de 20s libera em t=25.
    let recovered = engine.evaluate(&sample(5, Some(70.0), Some(50.0), &[1200, 1200]));
    assert_eq!(recovered.cpu.event, Some(ThermalEvent::Recovered));

    let hot = engine.evaluate(&sample(6, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(hot.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(hot.cpu.event, None);

    let still_cooldown = engine.evaluate(&sample(24, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(still_cooldown.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(still_cooldown.cpu.event, None);

    let freed = engine.evaluate(&sample(25, Some(85.0), Some(50.0), &[1200, 1200]));
    assert_eq!(freed.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(freed.cpu.event, Some(ThermalEvent::Warn));
}

#[test]
fn fan_zero_rpm_detects_individual_stopped_fan_above_guard_temp() {
    let mut engine = ThermalEngine::new(config());

    // GPU acima da guarda (55) mesmo com CPU fria: guarda usa a maior temperatura.
    let f1 = engine.evaluate(&sample(0, Some(40.0), Some(60.0), &[0, 1500]));
    assert_eq!(f1.fans.len(), 2);
    assert_eq!(f1.fans[0].consecutive_cycles, 1);
    assert!(!f1.fans[0].zero_rpm);
    assert!(!f1.fans[0].alert);
    assert_eq!(f1.fans[1].consecutive_cycles, 0);
    assert!(!f1.fans[1].zero_rpm);

    let f2 = engine.evaluate(&sample(1, Some(40.0), Some(60.0), &[0, 1500]));
    assert_eq!(f2.fans[0].consecutive_cycles, 2);
    assert!(!f2.fans[0].zero_rpm);

    let f3 = engine.evaluate(&sample(2, Some(40.0), Some(60.0), &[0, 1500]));
    assert_eq!(f3.fans[0].consecutive_cycles, 3);
    assert!(f3.fans[0].zero_rpm);
    assert!(f3.fans[0].alert);
    assert!(!f3.fans[1].zero_rpm);
    assert!(!f3.fans[1].alert);

    let f4 = engine.evaluate(&sample(3, Some(40.0), Some(60.0), &[0, 1500]));
    assert!(f4.fans[0].zero_rpm);
    assert!(!f4.fans[0].alert, "alerta só na detecção inicial");

    // Ventoinha 0 volta a girar: zera o contador dela e permite novo alerta futuro.
    let spinning = engine.evaluate(&sample(4, Some(40.0), Some(60.0), &[1500, 1500]));
    assert_eq!(spinning.fans[0].consecutive_cycles, 0);
    assert!(!spinning.fans[0].zero_rpm);

    engine.evaluate(&sample(5, Some(40.0), Some(60.0), &[0, 1500]));
    engine.evaluate(&sample(6, Some(40.0), Some(60.0), &[0, 1500]));
    let again = engine.evaluate(&sample(7, Some(40.0), Some(60.0), &[0, 1500]));
    assert_eq!(again.fans[0].consecutive_cycles, 3);
    assert!(again.fans[0].zero_rpm);
    assert!(again.fans[0].alert);
}

#[test]
fn fan_zero_rpm_respects_temperature_guard_and_resets_when_cooling() {
    let mut engine = ThermalEngine::new(config());

    for secs in 0..5 {
        let r = engine.evaluate(&sample(secs, Some(50.0), Some(40.0), &[0, 0]));
        for fan in &r.fans {
            assert!(!fan.zero_rpm);
            assert!(!fan.alert);
            assert_eq!(fan.consecutive_cycles, 0);
        }
    }

    engine.evaluate(&sample(10, Some(40.0), Some(60.0), &[0, 0]));
    let two = engine.evaluate(&sample(11, Some(40.0), Some(60.0), &[0, 0]));
    assert_eq!(two.fans[0].consecutive_cycles, 2);

    // Cair abaixo da guarda zera os contadores.
    let cooled = engine.evaluate(&sample(12, Some(50.0), Some(40.0), &[0, 0]));
    assert_eq!(cooled.fans[0].consecutive_cycles, 0);
    assert_eq!(cooled.fans[1].consecutive_cycles, 0);

    engine.evaluate(&sample(13, Some(40.0), Some(60.0), &[0, 0]));
    engine.evaluate(&sample(14, Some(40.0), Some(60.0), &[0, 0]));
    let alert = engine.evaluate(&sample(15, Some(40.0), Some(60.0), &[0, 0]));
    assert_eq!(alert.fans[0].consecutive_cycles, 3);
    assert!(alert.fans[0].alert);
    assert!(alert.fans[1].alert);
}
