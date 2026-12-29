use std::time::Duration;

use pc_guard_telemetry::{
    parse_lhm_json, parse_wmi_json, LhmSource, TelemetryError, WmiLhmClient, DEFAULT_WMI_TIMEOUT,
};

#[test]
fn parses_cpu_and_gpu_temperatures_and_fan_rpms_from_lhm_fixture() {
    let raw = include_str!("fixtures/lhm_data.json");
    let readings =
        parse_lhm_json(raw).expect("fixture JSON do LibreHardwareMonitor deve ser aceita");

    assert_eq!(readings.cpu_temp_c, Some(64.5));
    assert_eq!(readings.gpu_temp_c, Some(58.5));
    assert_eq!(readings.fan_rpms, vec![1200, 950]);
}

#[test]
fn lhm_parser_rejects_invalid_json_with_parse_error() {
    let err = parse_lhm_json("{ isto não é json").expect_err("JSON inválido deve retornar erro");
    assert!(
        err.to_string().to_lowercase().contains("json"),
        "erro deveria indicar JSON inválido: {err}"
    );
}

#[test]
fn parses_cpu_gpu_and_fans_from_wmi_sensor_fixture() {
    let raw = include_str!("fixtures/wmi_sensors.json");
    let readings = parse_wmi_json(raw).expect("fixture JSON do WMI deve ser aceita");

    assert_eq!(readings.cpu_temp_c, Some(64.5));
    assert_eq!(readings.gpu_temp_c, Some(58.5));
    assert_eq!(readings.fan_rpms, vec![1200, 950]);
}

#[test]
fn parses_wmi_rows_with_null_or_missing_instance_name() {
    let raw = include_str!("fixtures/wmi_null_instance.json");
    let readings = parse_wmi_json(raw).expect("InstanceName nulo ou ausente deve ser aceito");

    assert_eq!(readings.cpu_temp_c, Some(64.5));
    assert_eq!(readings.gpu_temp_c, None);
    assert_eq!(readings.fan_rpms, vec![1200]);
}

#[test]
fn converts_fahrenheit_temperatures_to_celsius() {
    let raw = include_str!("fixtures/lhm_fahrenheit.json");
    let readings = parse_lhm_json(raw).expect("fixture em Fahrenheit deve ser aceita");

    assert_eq!(readings.cpu_temp_c, Some(60.0));
    assert_eq!(readings.gpu_temp_c, Some(50.0));
}

#[test]
fn rejects_lhm_payload_without_lhm_structure() {
    let err = parse_lhm_json("{}").expect_err("objeto vazio deve ser rejeitado");
    assert!(
        matches!(err, TelemetryError::Json(_)),
        "erro deveria ser TelemetryError::Json: {err:?}"
    );
}

#[test]
fn prefers_dedicated_gpu_over_integrated_gpu_on_fallback() {
    let raw = include_str!("fixtures/lhm_gpu_priority.json");
    let readings =
        parse_lhm_json(raw).expect("fixture de GPU dedicada e integrada deve ser aceita");

    assert_eq!(
        readings.gpu_temp_c,
        Some(58.5),
        "GPU dedicada deve prevalecer sobre iGPU mesmo mais fria"
    );
}

#[test]
fn prefers_higher_temperature_when_gpu_scores_tie() {
    let raw = include_str!("fixtures/lhm_gpu_tie.json");
    let readings = parse_lhm_json(raw).expect("fixture de empate deve ser aceita");

    assert_eq!(readings.gpu_temp_c, Some(63.0));
}

#[test]
fn rejects_wmi_namespace_and_class_outside_strict_allowlist() {
    let cases = [
        (r"root\LibreHardwareMonitor'", "Sensor"),
        (r"root\LibreHardwareMonitor’", "Sensor"),
        (r"root\LibreHardwareMonitor", "Sensor; Remove-Item x"),
        (r"root\LibreHardwareMonitor", "Sensor\""),
        (r"root\Libre HardwareMonitor", "Sensor"),
        (r"root\LibreHardwareMonitor", "Sensor-Test"),
    ];

    for (namespace, class) in cases {
        let client = WmiLhmClient::new(namespace, class);
        let err = client
            .read()
            .expect_err("configuração fora da allowlist deve falhar antes do PowerShell");
        assert!(
            matches!(err, TelemetryError::Wmi(_)),
            "erro deveria ser TelemetryError::Wmi para ({namespace:?}, {class:?}): {err:?}"
        );
        assert!(
            err.to_string().to_lowercase().contains("inválid")
                || err.to_string().to_lowercase().contains("allowlist"),
            "erro deveria indicar configuração inválida: {err}"
        );
    }
}

#[test]
fn wmi_client_has_configurable_timeout_with_two_second_default() {
    assert_eq!(DEFAULT_WMI_TIMEOUT, Duration::from_secs(2));
    assert_eq!(
        WmiLhmClient::new(r"root\LibreHardwareMonitor", "Sensor").timeout(),
        Duration::from_secs(2)
    );
    assert_eq!(
        WmiLhmClient::with_timeout(
            r"root\LibreHardwareMonitor",
            "Sensor",
            Duration::from_millis(250)
        )
        .timeout(),
        Duration::from_millis(250)
    );
}
