use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use pc_guard_core::ports::TelemetrySource;
use pc_guard_telemetry::{
    LhmConfig, NvmlConfig, NvmlSource, TelemetryCollector, TelemetryConfig, TelemetryError,
    TelemetrySourceKind,
};

const LHM_FIXTURE: &str = include_str!("fixtures/lhm_data.json");

fn spawn_http_server(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("deve abrir porta local");
    let addr = listener.local_addr().expect("endereço local");
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/data.json")
}

fn spawn_lhm_http_server() -> String {
    spawn_http_server(LHM_FIXTURE)
}

fn offline_lhm_endpoint() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("deve abrir porta local");
    let addr = listener.local_addr().expect("endereço local");
    drop(listener);
    format!("http://{addr}/data.json")
}

// Mock apenas do serviço externo NVML: a máquina de teste/CI não tem GPU NVIDIA nem driver.
struct MockNvml {
    result: Result<f32, String>,
}

impl MockNvml {
    fn ok(temp_c: f32) -> Arc<dyn NvmlSource> {
        Arc::new(Self { result: Ok(temp_c) })
    }

    fn failing(message: &str) -> Arc<dyn NvmlSource> {
        Arc::new(Self {
            result: Err(message.to_string()),
        })
    }
}

impl NvmlSource for MockNvml {
    fn gpu_temp_c(&self) -> Result<f32, TelemetryError> {
        self.result
            .clone()
            .map_err(|message| TelemetryError::Nvml(message))
    }
}

fn collector_with_lhm(endpoint: String, nvml: Arc<dyn NvmlSource>) -> TelemetryCollector {
    let config = TelemetryConfig {
        lhm: LhmConfig::http_with_timeout(endpoint, Duration::from_millis(500)),
        nvml: NvmlConfig::default(),
    };
    TelemetryCollector::from_config_with_nvml(config, nvml)
        .expect("configuração HTTP local deve ser válida")
}

#[test]
fn merges_lhm_and_nvml_into_complete_telemetry() {
    let endpoint = spawn_lhm_http_server();
    let collector = collector_with_lhm(endpoint, MockNvml::ok(60.0));

    let snapshot = collector.sample_snapshot();

    assert_eq!(snapshot.telemetry.cpu_temp_c, Some(64.5));
    assert_eq!(
        snapshot.telemetry.gpu_temp_c,
        Some(60.0),
        "NVML é a fonte preferencial da temperatura da GPU quando disponível"
    );
    assert_eq!(snapshot.telemetry.fan_rpms, vec![1200, 950]);
    assert!(
        snapshot.unavailable_sources.is_empty(),
        "nenhuma fonte indisponível deveria ser reportada: {:?}",
        snapshot.unavailable_sources
    );
}

#[test]
fn implements_telemetry_source_port_with_merged_telemetry() {
    let endpoint = spawn_lhm_http_server();
    let collector = collector_with_lhm(endpoint, MockNvml::ok(60.0));
    let source: &dyn TelemetrySource = &collector;

    let telemetry = source.sample().expect("TelemetrySource deve amostrar");

    assert_eq!(telemetry.cpu_temp_c, Some(64.5));
    assert_eq!(telemetry.gpu_temp_c, Some(60.0));
    assert_eq!(telemetry.fan_rpms, vec![1200, 950]);
}

#[test]
fn lhm_offline_keeps_nvml_and_reports_lhm_unavailable() {
    let endpoint = offline_lhm_endpoint();
    let collector = collector_with_lhm(endpoint, MockNvml::ok(67.0));

    let snapshot = collector.sample_snapshot();

    assert_eq!(snapshot.telemetry.cpu_temp_c, None);
    assert_eq!(snapshot.telemetry.gpu_temp_c, Some(67.0));
    assert!(snapshot.telemetry.fan_rpms.is_empty());
    assert!(snapshot.is_source_unavailable(TelemetrySourceKind::LibreHardwareMonitor));
    assert!(!snapshot.is_source_unavailable(TelemetrySourceKind::Nvml));
    assert_eq!(snapshot.unavailable_sources.len(), 1);
    let lhm = &snapshot.unavailable_sources[0];
    assert_eq!(lhm.source, TelemetrySourceKind::LibreHardwareMonitor);
    assert!(
        !lhm.reason.trim().is_empty(),
        "motivo da indisponibilidade deve ser informado"
    );

    let telemetry = (&collector as &dyn TelemetrySource)
        .sample()
        .expect("falha do LHM não deve abortar a amostragem");
    assert_eq!(telemetry.gpu_temp_c, Some(67.0));
}

#[test]
fn nvml_failure_keeps_lhm_temperatures_and_fans_and_reports_nvml_unavailable() {
    let endpoint = spawn_lhm_http_server();
    let collector = collector_with_lhm(endpoint, MockNvml::failing("NVML indisponível no teste"));

    let snapshot = collector.sample_snapshot();

    assert_eq!(snapshot.telemetry.cpu_temp_c, Some(64.5));
    assert_eq!(
        snapshot.telemetry.gpu_temp_c,
        Some(58.5),
        "sem NVML, a temperatura da GPU deve vir do LHM"
    );
    assert_eq!(snapshot.telemetry.fan_rpms, vec![1200, 950]);
    assert!(snapshot.is_source_unavailable(TelemetrySourceKind::Nvml));
    assert!(!snapshot.is_source_unavailable(TelemetrySourceKind::LibreHardwareMonitor));
    assert_eq!(snapshot.unavailable_sources.len(), 1);
    let nvml = &snapshot.unavailable_sources[0];
    assert_eq!(nvml.source, TelemetrySourceKind::Nvml);
    assert!(
        nvml.reason.contains("NVML indisponível no teste"),
        "motivo deveria preservar a falha do NVML: {}",
        nvml.reason
    );
}

#[test]
fn both_sources_unavailable_reports_both_and_samples_empty_telemetry() {
    let endpoint = offline_lhm_endpoint();
    let collector = collector_with_lhm(endpoint, MockNvml::failing("driver ausente"));

    let snapshot = collector.sample_snapshot();

    assert_eq!(snapshot.telemetry.cpu_temp_c, None);
    assert_eq!(snapshot.telemetry.gpu_temp_c, None);
    assert!(snapshot.telemetry.fan_rpms.is_empty());
    assert!(snapshot.is_source_unavailable(TelemetrySourceKind::LibreHardwareMonitor));
    assert!(snapshot.is_source_unavailable(TelemetrySourceKind::Nvml));
    assert_eq!(snapshot.unavailable_sources.len(), 2);

    let telemetry = (&collector as &dyn TelemetrySource)
        .sample()
        .expect("falha de todas as fontes deve degradar para telemetria vazia");
    assert_eq!(telemetry.cpu_temp_c, None);
    assert_eq!(telemetry.gpu_temp_c, None);
    assert!(telemetry.fan_rpms.is_empty());
}

#[test]
fn invalid_lhm_payload_marks_source_unavailable_and_keeps_nvml() {
    let endpoint = spawn_http_server("{}");
    let collector = collector_with_lhm(endpoint, MockNvml::ok(65.0));

    let snapshot = collector.sample_snapshot();

    assert!(snapshot.is_source_unavailable(TelemetrySourceKind::LibreHardwareMonitor));
    assert!(!snapshot.is_source_unavailable(TelemetrySourceKind::Nvml));
    assert_eq!(snapshot.telemetry.cpu_temp_c, None);
    assert_eq!(snapshot.telemetry.gpu_temp_c, Some(65.0));
    assert!(snapshot.telemetry.fan_rpms.is_empty());
}

#[test]
fn snapshot_timestamp_is_filled_with_utc_now_on_sample() {
    let endpoint = spawn_lhm_http_server();
    let collector = collector_with_lhm(endpoint, MockNvml::ok(60.0));

    let before = chrono::Utc::now();
    let snapshot = collector.sample_snapshot();
    let after = chrono::Utc::now();

    assert!(
        snapshot.timestamp >= before && snapshot.timestamp <= after,
        "timestamp {} deveria estar entre {} e {}",
        snapshot.timestamp,
        before,
        after
    );
}
