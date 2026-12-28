use std::time::Duration;

use pc_guard_core::config::ThermalConfig;
use pc_guard_core::thermal::{
    FanComponent, FanSample, ThermalEngine, ThermalEvent, ThermalSample, ThermalSeverity,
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

fn fan(id: &str, component: FanComponent, rpm: u32) -> FanSample {
    FanSample {
        id: id.to_string(),
        component,
        rpm,
    }
}

fn running_fans() -> Vec<FanSample> {
    vec![
        fan("cpu-fan", FanComponent::Cpu, 1200),
        fan("gpu-fan", FanComponent::Gpu, 1200),
    ]
}

fn sample(
    secs: u64,
    cpu: Option<f32>,
    gpu: Option<f32>,
    fans: Vec<FanSample>,
) -> ThermalSample {
    ThermalSample::new(Duration::from_secs(secs), cpu, gpu, fans)
}

fn find_fan<'a>(
    evaluation: &'a pc_guard_core::thermal::ThermalEvaluation,
    id: &str,
) -> &'a pc_guard_core::thermal::FanEvaluation {
    evaluation
        .fans
        .iter()
        .find(|fan| fan.id == id)
        .unwrap_or_else(|| panic!("fan '{id}' não encontrada na avaliação"))
}

#[test]
fn cpu_and_gpu_are_evaluated_separately_with_independent_sustain() {
    let mut engine = ThermalEngine::new(config());

    // CPU quente, GPU fria: CPU entra em Warn após sustain; GPU segue Normal.
    let r0 = engine.evaluate(&sample(0, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(r0.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r0.cpu.event, None);
    assert_eq!(r0.gpu.severity, ThermalSeverity::Normal);
    assert_eq!(r0.gpu.event, None);

    let r2 = engine.evaluate(&sample(2, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(r2.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r2.cpu.event, None);

    let r4 = engine.evaluate(&sample(4, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(r4.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(r4.cpu.event, Some(ThermalEvent::Warn));
    assert_eq!(r4.gpu.severity, ThermalSeverity::Normal);
    assert_eq!(r4.gpu.event, None);
}

#[test]
fn gpu_uses_its_own_warn_and_crit_thresholds() {
    let mut engine = ThermalEngine::new(config());

    let r0 = engine.evaluate(&sample(0, Some(40.0), Some(72.0), running_fans()));
    assert_eq!(r0.gpu.severity, ThermalSeverity::Normal);

    let r4 = engine.evaluate(&sample(4, Some(40.0), Some(72.0), running_fans()));
    assert_eq!(r4.gpu.severity, ThermalSeverity::Warn);
    assert_eq!(r4.gpu.event, Some(ThermalEvent::Warn));
    assert_eq!(r4.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(r4.cpu.event, None);

    // Pico de crítico ainda não promove: precisa do sustain próprio em Crit.
    let r5 = engine.evaluate(&sample(5, Some(40.0), Some(86.0), running_fans()));
    assert_eq!(r5.gpu.severity, ThermalSeverity::Warn);
    assert_eq!(r5.gpu.event, None);

    let r9 = engine.evaluate(&sample(9, Some(40.0), Some(86.0), running_fans()));
    assert_eq!(r9.gpu.severity, ThermalSeverity::Crit);
    assert_eq!(r9.gpu.event, Some(ThermalEvent::Crit));
}

#[test]
fn warn_escalates_to_crit_only_after_crit_sustain() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), running_fans()));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(warn.cpu.event, Some(ThermalEvent::Warn));

    // Pico momentâneo >= crit_c por menos que sustain_secs não promove.
    let peak = engine.evaluate(&sample(5, Some(96.0), Some(50.0), running_fans()));
    assert_eq!(peak.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(peak.cpu.event, None);

    // Cair abaixo de crit_c (continuando em Warn) limpa o sustain de Crit.
    let below_crit = engine.evaluate(&sample(7, Some(90.0), Some(50.0), running_fans()));
    assert_eq!(below_crit.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(below_crit.cpu.event, None);

    // Novo início de sustain de Crit em t=8.
    let start = engine.evaluate(&sample(8, Some(96.0), Some(50.0), running_fans()));
    assert_eq!(start.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(start.cpu.event, None);

    let almost = engine.evaluate(&sample(11, Some(96.0), Some(50.0), running_fans()));
    assert_eq!(almost.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(almost.cpu.event, None);

    let crit = engine.evaluate(&sample(12, Some(96.0), Some(50.0), running_fans()));
    assert_eq!(crit.cpu.severity, ThermalSeverity::Crit);
    assert_eq!(crit.cpu.event, Some(ThermalEvent::Crit));
}

#[test]
fn hysteresis_keeps_warn_until_release_threshold_and_notifies_recovery() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), running_fans()));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);

    // 76 > 80 - 5 = 75: continua em Warn.
    let band = engine.evaluate(&sample(5, Some(76.0), Some(50.0), running_fans()));
    assert_eq!(band.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(band.cpu.event, None);

    let recovered = engine.evaluate(&sample(6, Some(75.0), Some(50.0), running_fans()));
    assert_eq!(recovered.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(recovered.cpu.event, Some(ThermalEvent::Recovered));
}

#[test]
fn notify_recovery_false_resets_state_silently_and_allows_new_alert_later() {
    let mut cfg = config();
    cfg.notify_recovery = false;
    let mut engine = ThermalEngine::new(cfg);

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), running_fans()));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(warn.cpu.severity, ThermalSeverity::Warn);

    // Recupera sem emitir evento, mas o estado volta a Normal.
    let recovered = engine.evaluate(&sample(5, Some(75.0), Some(50.0), running_fans()));
    assert_eq!(recovered.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(recovered.cpu.event, None);

    // Depois do cooldown, novo episódio precisa disparar novo alerta.
    engine.evaluate(&sample(25, Some(85.0), Some(50.0), running_fans()));
    let again = engine.evaluate(&sample(29, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(again.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(again.cpu.event, Some(ThermalEvent::Warn));
}

#[test]
fn cooldown_blocks_reactivation_until_elapsed() {
    let mut engine = ThermalEngine::new(config());

    engine.evaluate(&sample(0, Some(85.0), Some(50.0), running_fans()));
    let warn = engine.evaluate(&sample(4, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(warn.cpu.event, Some(ThermalEvent::Warn));

    // Recupera em t=5; cooldown de 20s libera em t=25.
    let recovered = engine.evaluate(&sample(5, Some(70.0), Some(50.0), running_fans()));
    assert_eq!(recovered.cpu.event, Some(ThermalEvent::Recovered));

    let hot = engine.evaluate(&sample(6, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(hot.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(hot.cpu.event, None);

    let still_cooldown = engine.evaluate(&sample(24, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(still_cooldown.cpu.severity, ThermalSeverity::Normal);
    assert_eq!(still_cooldown.cpu.event, None);

    let freed = engine.evaluate(&sample(25, Some(85.0), Some(50.0), running_fans()));
    assert_eq!(freed.cpu.severity, ThermalSeverity::Warn);
    assert_eq!(freed.cpu.event, Some(ThermalEvent::Warn));
}

#[test]
fn fan_zero_rpm_guard_uses_component_temperature() {
    let mut engine = ThermalEngine::new(config());
    let fans = vec![
        fan("cpu-fan", FanComponent::Cpu, 0),
        fan("gpu-fan", FanComponent::Gpu, 0),
        fan("sys-fan", FanComponent::System, 0),
    ];

    // CPU fria (40 < 55) e GPU quente (60 >= 55):
    // - fan da CPU não conta nem alerta;
    // - fan da GPU alerta após 3 ciclos;
    // - fan System usa max(CPU, GPU) e alerta após 3 ciclos.
    for cycle in 0..3u32 {
        let r = engine.evaluate(&sample(
            u64::from(cycle),
            Some(40.0),
            Some(60.0),
            fans.clone(),
        ));

        let cpu_fan = find_fan(&r, "cpu-fan");
        assert_eq!(cpu_fan.component, FanComponent::Cpu);
        assert_eq!(cpu_fan.consecutive_cycles, 0);
        assert!(!cpu_fan.zero_rpm);
        assert!(!cpu_fan.alert);

        let gpu_fan = find_fan(&r, "gpu-fan");
        assert_eq!(gpu_fan.component, FanComponent::Gpu);
        assert_eq!(gpu_fan.consecutive_cycles, cycle + 1);
        assert_eq!(gpu_fan.zero_rpm, cycle == 2);
        assert_eq!(gpu_fan.alert, cycle == 2);

        let sys_fan = find_fan(&r, "sys-fan");
        assert_eq!(sys_fan.component, FanComponent::System);
        assert_eq!(sys_fan.consecutive_cycles, cycle + 1);
        assert_eq!(sys_fan.zero_rpm, cycle == 2);
        assert_eq!(sys_fan.alert, cycle == 2);
    }
}

#[test]
fn fan_zero_rpm_counter_is_preserved_by_id_across_reordering() {
    let mut engine = ThermalEngine::new(config());

    let r0 = engine.evaluate(&sample(
        0,
        Some(60.0),
        Some(60.0),
        vec![
            fan("cpu-a", FanComponent::Cpu, 0),
            fan("gpu-b", FanComponent::Gpu, 0),
        ],
    ));
    assert_eq!(find_fan(&r0, "cpu-a").consecutive_cycles, 1);
    assert_eq!(find_fan(&r0, "gpu-b").consecutive_cycles, 1);

    // gpu-b muda de posição e uma fan nova aparece:
    // o contador da fan nova começa em 1 e não herda o da cpu-a.
    let r1 = engine.evaluate(&sample(
        1,
        Some(60.0),
        Some(60.0),
        vec![
            fan("nova", FanComponent::System, 0),
            fan("gpu-b", FanComponent::Gpu, 0),
            fan("cpu-a", FanComponent::Cpu, 0),
        ],
    ));
    assert_eq!(find_fan(&r1, "nova").consecutive_cycles, 1);
    assert!(!find_fan(&r1, "nova").zero_rpm);
    assert_eq!(find_fan(&r1, "gpu-b").consecutive_cycles, 2);
    assert!(!find_fan(&r1, "gpu-b").alert);
    assert_eq!(find_fan(&r1, "cpu-a").consecutive_cycles, 2);
    assert!(!find_fan(&r1, "cpu-a").alert);

    // Reordenação mantém os contadores por id; cpu-a e gpu-b chegam a 3 e alertam.
    let r2 = engine.evaluate(&sample(
        2,
        Some(60.0),
        Some(60.0),
        vec![
            fan("gpu-b", FanComponent::Gpu, 0),
            fan("nova", FanComponent::System, 0),
            fan("cpu-a", FanComponent::Cpu, 0),
        ],
    ));
    let cpu_a = find_fan(&r2, "cpu-a");
    assert_eq!(cpu_a.consecutive_cycles, 3);
    assert!(cpu_a.zero_rpm);
    assert!(cpu_a.alert);
    let gpu_b = find_fan(&r2, "gpu-b");
    assert_eq!(gpu_b.consecutive_cycles, 3);
    assert!(gpu_b.zero_rpm);
    assert!(gpu_b.alert);
    let nova = find_fan(&r2, "nova");
    assert_eq!(nova.consecutive_cycles, 2);
    assert!(!nova.zero_rpm);
    assert!(!nova.alert);

    let r3 = engine.evaluate(&sample(
        3,
        Some(60.0),
        Some(60.0),
        vec![
            fan("cpu-a", FanComponent::Cpu, 0),
            fan("gpu-b", FanComponent::Gpu, 0),
            fan("nova", FanComponent::System, 0),
        ],
    ));
    let nova = find_fan(&r3, "nova");
    assert_eq!(nova.consecutive_cycles, 3);
    assert!(nova.zero_rpm);
    assert!(nova.alert);
    let cpu_a = find_fan(&r3, "cpu-a");
    assert_eq!(cpu_a.consecutive_cycles, 4);
    assert!(cpu_a.zero_rpm);
    assert!(!cpu_a.alert, "alerta só na detecção inicial");
}

#[test]
fn fan_zero_rpm_sequence_resets_when_fan_is_absent_from_sample() {
    let mut engine = ThermalEngine::new(config());

    let stopped = vec![fan("fan-a", FanComponent::Cpu, 0)];

    let first = engine.evaluate(&sample(0, Some(60.0), Some(60.0), stopped.clone()));
    assert_eq!(find_fan(&first, "fan-a").consecutive_cycles, 1);
    assert!(!find_fan(&first, "fan-a").zero_rpm);
    assert!(!find_fan(&first, "fan-a").alert);

    let second = engine.evaluate(&sample(1, Some(60.0), Some(60.0), stopped.clone()));
    assert_eq!(find_fan(&second, "fan-a").consecutive_cycles, 2);
    assert!(!find_fan(&second, "fan-a").zero_rpm);
    assert!(!find_fan(&second, "fan-a").alert);

    // Ausência da fan interrompe a sequência de ciclos consecutivos.
    let absent = engine.evaluate(&sample(
        2,
        Some(60.0),
        Some(60.0),
        vec![fan("outra", FanComponent::Gpu, 1500)],
    ));
    assert!(absent.fans.iter().all(|fan| fan.id != "fan-a"));

    // No primeiro ciclo do novo episódio, o contador recomeça em 1 e não alerta.
    let reappeared = engine.evaluate(&sample(3, Some(60.0), Some(60.0), stopped.clone()));
    let fan_a = find_fan(&reappeared, "fan-a");
    assert_eq!(fan_a.consecutive_cycles, 1);
    assert!(!fan_a.zero_rpm);
    assert!(!fan_a.alert, "não deve disparar alerta herdando os 2 ciclos antigos");

    engine.evaluate(&sample(4, Some(60.0), Some(60.0), stopped.clone()));
    let third = engine.evaluate(&sample(5, Some(60.0), Some(60.0), stopped));
    let fan_a = find_fan(&third, "fan-a");
    assert_eq!(fan_a.consecutive_cycles, 3);
    assert!(fan_a.zero_rpm);
    assert!(fan_a.alert, "deve exigir 3 ciclos consecutivos novamente");
}

#[test]
fn fan_zero_rpm_respects_temperature_guard_and_resets_when_cooling() {
    let mut engine = ThermalEngine::new(config());
    let fans = vec![
        fan("fan-a", FanComponent::System, 0),
        fan("fan-b", FanComponent::System, 0),
    ];

    for secs in 0..5 {
        let r = engine.evaluate(&sample(secs, Some(50.0), Some(40.0), fans.clone()));
        for fan in &r.fans {
            assert!(!fan.zero_rpm);
            assert!(!fan.alert);
            assert_eq!(fan.consecutive_cycles, 0);
        }
    }

    engine.evaluate(&sample(10, Some(40.0), Some(60.0), fans.clone()));
    let two = engine.evaluate(&sample(11, Some(40.0), Some(60.0), fans.clone()));
    assert_eq!(find_fan(&two, "fan-a").consecutive_cycles, 2);

    // Cair abaixo da guarda zera os contadores.
    let cooled = engine.evaluate(&sample(12, Some(50.0), Some(40.0), fans.clone()));
    assert_eq!(find_fan(&cooled, "fan-a").consecutive_cycles, 0);
    assert_eq!(find_fan(&cooled, "fan-b").consecutive_cycles, 0);

    engine.evaluate(&sample(13, Some(40.0), Some(60.0), fans.clone()));
    engine.evaluate(&sample(14, Some(40.0), Some(60.0), fans.clone()));
    let alert = engine.evaluate(&sample(15, Some(40.0), Some(60.0), fans));
    assert_eq!(find_fan(&alert, "fan-a").consecutive_cycles, 3);
    assert!(find_fan(&alert, "fan-a").alert);
    assert!(find_fan(&alert, "fan-b").alert);
}

#[test]
fn fan_zero_rpm_resets_individual_fan_when_it_spins() {
    let mut engine = ThermalEngine::new(config());

    let stopped = vec![
        fan("fan-0", FanComponent::System, 0),
        fan("fan-1", FanComponent::System, 1500),
    ];
    engine.evaluate(&sample(0, Some(60.0), Some(60.0), stopped.clone()));
    let two = engine.evaluate(&sample(1, Some(60.0), Some(60.0), stopped.clone()));
    assert_eq!(find_fan(&two, "fan-0").consecutive_cycles, 2);
    assert_eq!(find_fan(&two, "fan-1").consecutive_cycles, 0);

    // fan-0 volta a girar: zera o contador dela e permite novo alerta futuro.
    let spinning = engine.evaluate(&sample(
        2,
        Some(60.0),
        Some(60.0),
        vec![
            fan("fan-0", FanComponent::System, 1500),
            fan("fan-1", FanComponent::System, 1500),
        ],
    ));
    assert_eq!(find_fan(&spinning, "fan-0").consecutive_cycles, 0);
    assert!(!find_fan(&spinning, "fan-0").zero_rpm);

    engine.evaluate(&sample(3, Some(60.0), Some(60.0), stopped.clone()));
    engine.evaluate(&sample(4, Some(60.0), Some(60.0), stopped.clone()));
    let again = engine.evaluate(&sample(5, Some(60.0), Some(60.0), stopped));
    assert_eq!(find_fan(&again, "fan-0").consecutive_cycles, 3);
    assert!(find_fan(&again, "fan-0").zero_rpm);
    assert!(find_fan(&again, "fan-0").alert);
}
