use pc_guard_telemetry::{parse_lhm_json, parse_wmi_json};

#[test]
fn parses_cpu_and_gpu_temperatures_and_fan_rpms_from_lhm_fixture() {
    let raw = include_str!("fixtures/lhm_data.json");
    let readings = parse_lhm_json(raw).expect("fixture JSON do LibreHardwareMonitor deve ser aceita");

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
