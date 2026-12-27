use std::time::Duration;

use pc_guard_core::config::ThermalConfig;
use pc_guard_core::thermal::{
    ThermalEngine, ThermalMode, ThermalSample, ThermalTransition,
};

fn config() -> ThermalConfig {
    ThermalConfig {
        refresh_hz: 2,
        high_temp_celsius: 80.0,
        hysteresis_celsius: 5.0,
        sustain_secs: 4,
        cooldown_secs: 20,
        recovery_enabled: true,
        fan_zero_rpm_guard_celsius: 55.0,
        fan_zero_rpm_cycles: 3,
    }
}

fn sample(secs: u64, temp: f32, rpms: &[u32]) -> ThermalSample {
    ThermalSample::new(Duration::from_secs(secs), temp, rpms.to_vec())
}

#[test]
fn activation_requires_sustained_high_temperature() {
    let mut engine = ThermalEngine::new(config());

    let r0 = engine.evaluate(&sample(0, 85.0, &[1200]));
    assert_eq!(r0.mode, ThermalMode::Normal);
    assert_eq!(r0.transition, None);

    let r1 = engine.evaluate(&sample(2, 85.0, &[1200]));
    assert_eq!(r1.mode, ThermalMode::Normal);
    assert_eq!(r1.transition, None);

    let r2 = engine.evaluate(&sample(4, 85.0, &[1200]));
    assert_eq!(r2.mode, ThermalMode::Active);
    assert_eq!(r2.transition, Some(ThermalTransition::Activated));
    assert_eq!(engine.mode(), ThermalMode::Active);
}

#[test]
fn sustain_timer_resets_when_temperature_drops() {
    let mut engine = ThermalEngine::new(config());

    assert_eq!(
        engine.evaluate(&sample(0, 85.0, &[1200])).transition,
        None
    );
    assert_eq!(
        engine.evaluate(&sample(2, 70.0, &[1200])).transition,
        None
    );

    assert_eq!(
        engine.evaluate(&sample(3, 85.0, &[1200])).transition,
        None
    );
    assert_eq!(
        engine.evaluate(&sample(6, 85.0, &[1200])).transition,
        None
    );
    let activated = engine.evaluate(&sample(7, 85.0, &[1200]));
    assert_eq!(activated.mode, ThermalMode::Active);
    assert_eq!(activated.transition, Some(ThermalTransition::Activated));
}

#[test]
fn hysteresis_keeps_active_until_release_threshold() {
    let mut engine = ThermalEngine::new(config());
    engine.evaluate(&sample(0, 85.0, &[1200]));
    let activated = engine.evaluate(&sample(4, 85.0, &[1200]));
    assert_eq!(activated.mode, ThermalMode::Active);

    let in_band = engine.evaluate(&sample(5, 76.0, &[1200]));
    assert_eq!(in_band.mode, ThermalMode::Active);
    assert_eq!(in_band.transition, None);

    let released = engine.evaluate(&sample(6, 75.0, &[1200]));
    assert_eq!(released.mode, ThermalMode::Normal);
    assert_eq!(released.transition, Some(ThermalTransition::Deactivated));
}

#[test]
fn recovery_can_be_disabled() {
    let mut cfg = config();
    cfg.recovery_enabled = false;
    let mut engine = ThermalEngine::new(cfg);

    engine.evaluate(&sample(0, 85.0, &[1200]));
    assert_eq!(
        engine.evaluate(&sample(4, 85.0, &[1200])).transition,
        Some(ThermalTransition::Activated)
    );

    let cold = engine.evaluate(&sample(5, 40.0, &[1200]));
    assert_eq!(cold.mode, ThermalMode::Active);
    assert_eq!(cold.transition, None);

    let still_cold = engine.evaluate(&sample(100, 40.0, &[1200]));
    assert_eq!(still_cold.mode, ThermalMode::Active);
    assert_eq!(still_cold.transition, None);
    assert_eq!(engine.mode(), ThermalMode::Active);
}

#[test]
fn cooldown_blocks_early_reactivation() {
    let mut engine = ThermalEngine::new(config());
    engine.evaluate(&sample(0, 85.0, &[1200]));
    assert_eq!(
        engine.evaluate(&sample(4, 85.0, &[1200])).transition,
        Some(ThermalTransition::Activated)
    );
    // Desativa em t=5; cooldown de 20s libera em t=25.
    assert_eq!(
        engine.evaluate(&sample(5, 70.0, &[1200])).transition,
        Some(ThermalTransition::Deactivated)
    );

    // Esquenta de novo em t=6 e permanece quente.
    assert_eq!(
        engine.evaluate(&sample(6, 85.0, &[1200])).transition,
        None
    );
    assert_eq!(
        engine.evaluate(&sample(24, 85.0, &[1200])).transition,
        None
    );

    let activated_again = engine.evaluate(&sample(25, 85.0, &[1200]));
    assert_eq!(activated_again.mode, ThermalMode::Active);
    assert_eq!(
        activated_again.transition,
        Some(ThermalTransition::Activated)
    );
}

#[test]
fn fan_zero_rpm_alert_requires_temperature_guard_and_consecutive_cycles() {
    let mut engine = ThermalEngine::new(config());

    // Abaixo da guarda: ventoinha parada é permitida e não acumula ciclos.
    for secs in 0..5 {
        let r = engine.evaluate(&sample(secs, 50.0, &[0, 0]));
        assert!(!r.fan_zero_rpm);
        assert!(!r.fan_zero_rpm_alert);
        assert_eq!(r.fan_zero_rpm_cycles, 0);
    }

    let c1 = engine.evaluate(&sample(10, 56.0, &[0, 0]));
    assert_eq!(c1.fan_zero_rpm_cycles, 1);
    assert!(!c1.fan_zero_rpm);

    let c2 = engine.evaluate(&sample(11, 56.0, &[0, 0]));
    assert_eq!(c2.fan_zero_rpm_cycles, 2);
    assert!(!c2.fan_zero_rpm);

    let c3 = engine.evaluate(&sample(12, 56.0, &[0, 0]));
    assert_eq!(c3.fan_zero_rpm_cycles, 3);
    assert!(c3.fan_zero_rpm);
    assert!(c3.fan_zero_rpm_alert);

    let c4 = engine.evaluate(&sample(13, 56.0, &[0, 0]));
    assert_eq!(c4.fan_zero_rpm_cycles, 4);
    assert!(c4.fan_zero_rpm);
    assert!(!c4.fan_zero_rpm_alert, "alerta só na detecção inicial");
}

#[test]
fn fan_zero_rpm_cycles_reset_when_any_fan_spins_or_temperature_cools() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, 60.0, &[0, 0]));
    let two = engine.evaluate(&sample(1, 60.0, &[0, 0]));
    assert_eq!(two.fan_zero_rpm_cycles, 2);

    // Uma ventoinha girando zera o contador.
    let spinning = engine.evaluate(&sample(2, 60.0, &[0, 1500]));
    assert_eq!(spinning.fan_zero_rpm_cycles, 0);
    assert!(!spinning.fan_zero_rpm);

    engine.evaluate(&sample(3, 60.0, &[0, 0]));
    let two_again = engine.evaluate(&sample(4, 60.0, &[0, 0]));
    assert_eq!(two_again.fan_zero_rpm_cycles, 2);
    assert!(!two_again.fan_zero_rpm);

    // Temperatura abaixo da guarda também zera.
    let cooled = engine.evaluate(&sample(5, 40.0, &[0, 0]));
    assert_eq!(cooled.fan_zero_rpm_cycles, 0);
    assert!(!cooled.fan_zero_rpm);

    engine.evaluate(&sample(6, 60.0, &[0, 0]));
    engine.evaluate(&sample(7, 60.0, &[0, 0]));
    let alert = engine.evaluate(&sample(8, 60.0, &[0, 0]));
    assert_eq!(alert.fan_zero_rpm_cycles, 3);
    assert!(alert.fan_zero_rpm);
    assert!(alert.fan_zero_rpm_alert);
}
