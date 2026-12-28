use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use pc_guard_core::config::{AppConfig, AppLaunch, DisplayTarget, ProfileConfig};
use pc_guard_core::ports::{Alert, AlertSink, PowerEvent, Telemetry, TelemetrySource};
use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{connect_named_pipe, IpcClient};
use pc_guard_profiles::{DisplayBackend, DisplayMode, PowerBackend, ProcessBackend};
use pc_guard_service::{
    alert_queue_path_for, state_path_for, Clock, Daemon, DaemonDependencies, DaemonOptions,
    FixedAlertSinkFactory, PowerMonitor, ShutdownHandle,
};
use tempfile::TempDir;
use tokio::net::windows::named_pipe::NamedPipeClient;

static PIPE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_pipe(tag: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("relógio após epoch")
        .as_nanos();
    let n = PIPE_COUNTER.fetch_add(1, Ordering::SeqCst);
    format!(
        r"\\.\pipe\pc-guard-service-{tag}-{}-{nanos}-{n}",
        std::process::id()
    )
}

fn base_config() -> AppConfig {
    let mut cfg = AppConfig::default_starter();
    cfg.general.log_level = "warn".to_string();
    cfg.telegram.enabled = false;
    cfg.power.enabled = true;
    cfg.power.poll_interval_secs = 1;
    cfg.power.event_ids = vec![41, 6008];
    cfg.thermal.refresh_hz = 100;
    cfg.thermal.cpu_warn_c = 80.0;
    cfg.thermal.cpu_crit_c = 95.0;
    cfg.thermal.gpu_warn_c = 75.0;
    cfg.thermal.gpu_crit_c = 88.0;
    cfg.thermal.hysteresis_c = 5.0;
    cfg.thermal.sustain_secs = 2;
    cfg.thermal.cooldown_secs = 60;
    cfg.thermal.fan_zero_rpm_guard_temp_c = 55.0;
    cfg.thermal.fan_zero_rpm_cycles = 3;
    cfg.thermal.notify_recovery = true;

    cfg.profiles = BTreeMap::new();
    cfg.profiles.insert(
        "trabalho".to_string(),
        ProfileConfig {
            description: "Trabalho".to_string(),
            power_plan: Some("Equilibrado".to_string()),
            displays: vec![DisplayTarget {
                name: "Principal".to_string(),
                device: r"\\.\DISPLAY1".to_string(),
                width: 1920,
                height: 1080,
                refresh_hz: 60,
            }],
            launch_apps: vec![AppLaunch {
                name: "Bloco de Notas".to_string(),
                executable: "notepad.exe".to_string(),
                args: vec![],
            }],
            close_apps: vec!["discord".to_string()],
        },
    );
    cfg.profiles.insert(
        "jogo".to_string(),
        ProfileConfig {
            description: "Jogos".to_string(),
            power_plan: Some("Alto desempenho".to_string()),
            displays: vec![DisplayTarget {
                name: "Principal".to_string(),
                device: r"\\.\DISPLAY1".to_string(),
                width: 2560,
                height: 1440,
                refresh_hz: 144,
            }],
            launch_apps: vec![AppLaunch {
                name: "Steam".to_string(),
                executable: "steam.exe".to_string(),
                args: vec![],
            }],
            close_apps: vec!["teams".to_string()],
        },
    );
    cfg
}

fn write_config(path: &Path, cfg: &AppConfig) {
    let toml = cfg.to_toml_string().expect("serializar config de teste");
    fs::write(path, toml).expect("escrever config de teste");
}

#[derive(Default)]
struct RecordingAlerts {
    alerts: Mutex<Vec<Alert>>,
}

impl RecordingAlerts {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn snapshot(&self) -> Vec<Alert> {
        self.alerts.lock().unwrap().clone()
    }

    fn len(&self) -> usize {
        self.alerts.lock().unwrap().len()
    }
}

impl AlertSink for RecordingAlerts {
    fn send(&self, alert: &Alert) -> anyhow::Result<()> {
        self.alerts.lock().unwrap().push(alert.clone());
        Ok(())
    }
}

/// Relógio controlado: cada leitura avança um segundo, permitindo testar
/// sustain e histerese sem esperar segundos reais.
struct StepClock {
    next_secs: AtomicU64,
}

impl StepClock {
    fn stepping_one_second() -> Self {
        Self {
            next_secs: AtomicU64::new(0),
        }
    }
}

impl Clock for StepClock {
    fn now(&self) -> Duration {
        let current = self.next_secs.fetch_add(1, Ordering::SeqCst);
        Duration::from_secs(current)
    }
}

struct ScriptedTelemetry {
    queued: Mutex<VecDeque<Telemetry>>,
    calls: AtomicUsize,
}

impl ScriptedTelemetry {
    fn new(samples: Vec<Telemetry>) -> Self {
        Self {
            queued: Mutex::new(samples.into()),
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl TelemetrySource for ScriptedTelemetry {
    fn sample(&self) -> anyhow::Result<Telemetry> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let next = self.queued.lock().unwrap().pop_front();
        Ok(next.unwrap_or(Telemetry {
            cpu_temp_c: Some(52.5),
            gpu_temp_c: Some(48.0),
            fan_rpms: vec![1200],
        }))
    }
}

fn telemetry_sample(cpu: Option<f32>, gpu: Option<f32>) -> Telemetry {
    Telemetry {
        cpu_temp_c: cpu,
        gpu_temp_c: gpu,
        fan_rpms: vec![1200],
    }
}

struct ScriptedPower {
    events: Vec<PowerEvent>,
    acknowledged: Mutex<u64>,
    polls: AtomicUsize,
}

impl ScriptedPower {
    fn new(mut events: Vec<PowerEvent>) -> Self {
        events.sort_by_key(|event| event.record_id);
        Self {
            events,
            acknowledged: Mutex::new(0),
            polls: AtomicUsize::new(0),
        }
    }

    fn acknowledged(&self) -> u64 {
        *self.acknowledged.lock().unwrap()
    }

    fn polls(&self) -> usize {
        self.polls.load(Ordering::SeqCst)
    }
}

impl PowerMonitor for ScriptedPower {
    fn poll(&self, _event_ids: &[u32]) -> anyhow::Result<Vec<PowerEvent>> {
        self.polls.fetch_add(1, Ordering::SeqCst);
        let ack = self.acknowledged();
        Ok(self
            .events
            .iter()
            .filter(|event| event.record_id > ack)
            .cloned()
            .collect())
    }

    fn acknowledge(&self, record_id: u64) {
        let mut ack = self.acknowledged.lock().unwrap();
        if record_id > *ack {
            *ack = record_id;
        }
    }
}

fn power_event(record_id: u64, event_id: u32, message: &str) -> PowerEvent {
    PowerEvent {
        record_id,
        event_id,
        timestamp: Utc::now(),
        message: message.to_string(),
    }
}

struct MockPower {
    plan: Mutex<Option<String>>,
}

impl MockPower {
    fn new(plan: &str) -> Self {
        Self {
            plan: Mutex::new(Some(plan.to_string())),
        }
    }

    fn plan(&self) -> Option<String> {
        self.plan.lock().unwrap().clone()
    }
}

impl PowerBackend for MockPower {
    fn current_plan(&self) -> anyhow::Result<Option<String>> {
        Ok(self.plan())
    }

    fn set_plan(&self, plan: &str) -> anyhow::Result<()> {
        *self.plan.lock().unwrap() = Some(plan.to_string());
        Ok(())
    }
}

fn display_mode(device: &str, width: u32, height: u32, refresh_hz: u32) -> DisplayMode {
    DisplayMode {
        device: device.to_string(),
        width,
        height,
        refresh_hz,
    }
}

struct MockDisplay {
    supported: HashMap<String, Vec<DisplayMode>>,
    current: Mutex<HashMap<String, DisplayMode>>,
}

impl MockDisplay {
    fn new() -> Self {
        let device = r"\\.\DISPLAY1".to_string();
        let mut supported = HashMap::new();
        supported.insert(
            device.clone(),
            vec![
                display_mode(&device, 1920, 1080, 60),
                display_mode(&device, 2560, 1440, 144),
            ],
        );
        let mut current = HashMap::new();
        current.insert(device.clone(), display_mode(&device, 1920, 1080, 60));
        Self {
            supported,
            current: Mutex::new(current),
        }
    }

    fn current_for(&self, device: &str) -> Option<DisplayMode> {
        self.current.lock().unwrap().get(device).cloned()
    }
}

impl DisplayBackend for MockDisplay {
    fn list_modes(&self, device: &str) -> anyhow::Result<Vec<DisplayMode>> {
        Ok(self.supported.get(device).cloned().unwrap_or_default())
    }

    fn current_modes(&self) -> anyhow::Result<Vec<DisplayMode>> {
        let mut modes: Vec<DisplayMode> = self
            .current
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        modes.sort_by(|a, b| a.device.cmp(&b.device));
        Ok(modes)
    }

    fn apply_mode(&self, mode: &DisplayMode) -> anyhow::Result<()> {
        let available = self.supported.get(&mode.device).cloned().unwrap_or_default();
        if !available.iter().any(|candidate| {
            candidate.width == mode.width
                && candidate.height == mode.height
                && candidate.refresh_hz == mode.refresh_hz
        }) {
            anyhow::bail!(
                "modo não suportado: {} {}x{}@{}",
                mode.device,
                mode.width,
                mode.height,
                mode.refresh_hz
            );
        }
        self.current
            .lock()
            .unwrap()
            .insert(mode.device.clone(), mode.clone());
        Ok(())
    }
}

#[derive(Default)]
struct MockProcess {
    closed: Mutex<Vec<String>>,
    launched: Mutex<Vec<String>>,
}

impl MockProcess {
    fn new() -> Self {
        Self::default()
    }

    fn closed(&self) -> Vec<String> {
        self.closed.lock().unwrap().clone()
    }

    fn launched(&self) -> Vec<String> {
        self.launched.lock().unwrap().clone()
    }
}

impl ProcessBackend for MockProcess {
    fn close_app(&self, app: &str) -> anyhow::Result<()> {
        self.closed.lock().unwrap().push(app.to_string());
        Ok(())
    }

    fn launch_app(&self, app: &AppLaunch) -> anyhow::Result<()> {
        self.launched
            .lock()
            .unwrap()
            .push(app.executable.clone());
        Ok(())
    }
}

struct MockBackends {
    power: Arc<MockPower>,
    display: Arc<MockDisplay>,
    process: Arc<MockProcess>,
}

fn mock_backends() -> MockBackends {
    MockBackends {
        power: Arc::new(MockPower::new("Equilibrado")),
        display: Arc::new(MockDisplay::new()),
        process: Arc::new(MockProcess::new()),
    }
}

fn dependencies(
    alerts: Arc<RecordingAlerts>,
    telemetry: Arc<ScriptedTelemetry>,
    power: Arc<ScriptedPower>,
    clock: Arc<dyn Clock>,
) -> (DaemonDependencies, MockBackends) {
    let backends = mock_backends();
    let deps = DaemonDependencies {
        power,
        telemetry,
        alerts: Arc::new(FixedAlertSinkFactory::new(alerts)),
        power_backend: backends.power.clone(),
        display_backend: backends.display.clone(),
        process_backend: backends.process.clone(),
        clock,
    };
    (deps, backends)
}

struct RunningDaemon {
    _dir: TempDir,
    config_path: PathBuf,
    pipe: String,
    shutdown: ShutdownHandle,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl RunningDaemon {
    async fn start(cfg: &AppConfig, deps: DaemonDependencies) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("config.toml");
        write_config(&config_path, cfg);
        let pipe = unique_pipe("test");
        let options = DaemonOptions {
            config_path: config_path.clone(),
            pipe_name: pipe.clone(),
        };
        let daemon = Daemon::new(options, deps).expect("criar daemon");
        let shutdown = daemon.shutdown_handle();
        let task = tokio::spawn(daemon.run());
        let probe = connect_pipe(&pipe).await;
        drop(probe);
        Self {
            _dir: dir,
            config_path,
            pipe,
            shutdown,
            task,
        }
    }

    async fn stop(self) -> anyhow::Result<()> {
        self.shutdown.shutdown();
        match tokio::time::timeout(Duration::from_secs(5), self.task).await {
            Ok(joined) => joined.expect("tarefa do daemon não pode entrar em panic"),
            Err(_) => anyhow::bail!("timeout aguardando encerramento do daemon"),
        }
    }
}

async fn connect_pipe(pipe: &str) -> IpcClient<NamedPipeClient> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match connect_named_pipe(pipe).await {
            Ok(stream) => return IpcClient::new(stream),
            Err(err) => {
                if Instant::now() >= deadline {
                    panic!("não foi possível conectar ao Named Pipe '{pipe}': {err}");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
}

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

async fn send_command(
    client: &mut IpcClient<NamedPipeClient>,
    command: IpcCommand,
) -> IpcResponse {
    let id = format!(
        "test-{}",
        REQUEST_COUNTER.fetch_add(1, Ordering::SeqCst)
    );
    client
        .request(IpcRequest::new(id, command))
        .await
        .expect("requisição IPC deve obter resposta")
}

async fn wait_for_alerts(
    sink: &RecordingAlerts,
    expected: usize,
    timeout: Duration,
) -> Vec<Alert> {
    let deadline = Instant::now() + timeout;
    loop {
        let current = sink.snapshot();
        if current.len() >= expected {
            return current;
        }
        if Instant::now() >= deadline {
            panic!(
                "timeout aguardando {expected} alerta(s); recebidos {}: {current:?}",
                current.len()
            );
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_until<F>(condition: F, timeout: Duration, description: &str)
where
    F: Fn() -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return;
        }
        if Instant::now() >= deadline {
            panic!("timeout aguardando {description}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn daemon_starts_serves_and_shuts_down_cleanly() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![]));
    let power = Arc::new(ScriptedPower::new(vec![]));
    let (deps, _backends) = dependencies(
        alerts,
        telemetry,
        power,
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    let pipe = running.pipe.clone();

    let mut client = connect_pipe(&pipe).await;
    let response = send_command(&mut client, IpcCommand::GetStatus).await;
    assert!(response.ok, "GetStatus deveria responder ok: {response:?}");
    drop(client);

    running.stop().await.expect("shutdown deve ser limpo");

    let after_shutdown = tokio::time::timeout(
        Duration::from_secs(2),
        connect_named_pipe(&pipe),
    )
    .await;
    match after_shutdown {
        Ok(Err(_)) => {}
        Ok(Ok(_)) => panic!("Named Pipe ainda aceitou conexão após o shutdown"),
        Err(_) => panic!("timeout ao verificar encerramento do Named Pipe"),
    }
}

#[tokio::test]
async fn power_events_41_and_6008_trigger_alerts_and_persist_cursor() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![]));
    let power = Arc::new(ScriptedPower::new(vec![
        power_event(182345, 41, "reinício sem desligamento normal"),
        power_event(182346, 6008, "encerramento anterior foi inesperado"),
    ]));
    let (deps, _backends) = dependencies(
        alerts.clone(),
        telemetry,
        power.clone(),
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    let received = wait_for_alerts(&alerts, 2, Duration::from_secs(5)).await;
    assert_eq!(received.len(), 2, "cada evento deve gerar um alerta: {received:?}");

    let combined: String = received
        .iter()
        .map(|alert| format!("{} {}", alert.title, alert.message))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        combined.contains("41") && combined.contains("reinício sem desligamento normal"),
        "alerta do evento 41 deve trazer id e mensagem do evento: {combined}"
    );
    assert!(
        combined.contains("6008") && combined.contains("encerramento anterior foi inesperado"),
        "alerta do evento 6008 deve trazer id e mensagem do evento: {combined}"
    );
    assert!(
        received
            .iter()
            .all(|alert| alert.title.to_lowercase().contains("energia")
                || alert.title.to_lowercase().contains("reinício")),
        "títulos devem indicar queda de energia/reinício: {received:?}"
    );

    wait_until(
        || power.acknowledged() == 182346,
        Duration::from_secs(3),
        "cursor de energia reconhecido",
    )
    .await;
    wait_until(
        || power.polls() >= 2,
        Duration::from_secs(3),
        "segunda consulta ao log de energia",
    )
    .await;
    assert_eq!(
        alerts.len(),
        2,
        "eventos já processados não podem gerar alertas repetidos"
    );

    let state_path = state_path_for(&running.config_path);
    let state: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(&state_path).expect("state.json deve existir após processar evento"),
    )
    .expect("state.json deve ser JSON válido");
    assert_eq!(
        state["last_power_record_id"].as_u64(),
        Some(182346),
        "último EventRecordID processado deve ser persistido: {state}"
    );

    running.stop().await.expect("shutdown limpo");
}

#[tokio::test]
async fn thermal_cycle_alerts_with_hysteresis() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![
        telemetry_sample(Some(85.0), Some(40.0)),
        telemetry_sample(Some(85.0), Some(40.0)),
        telemetry_sample(Some(85.0), Some(40.0)),
        telemetry_sample(Some(76.0), Some(40.0)),
        telemetry_sample(Some(75.0), Some(40.0)),
    ]));
    let power = Arc::new(ScriptedPower::new(vec![]));
    let (deps, _backends) = dependencies(
        alerts.clone(),
        telemetry.clone(),
        power,
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    let received = wait_for_alerts(&alerts, 2, Duration::from_secs(5)).await;
    wait_until(
        || telemetry.calls() >= 5,
        Duration::from_secs(3),
        "amostras do ciclo térmico",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let final_alerts = alerts.snapshot();
    assert_eq!(
        final_alerts.len(),
        2,
        "76°C dentro da histerese não pode gerar alerta e 75°C deve recuperar: {final_alerts:?} \
         (primeiro alerta recebido antes da checagem: {received:?})"
    );
    let warn = &final_alerts[0];
    let warn_text = format!("{} {}", warn.title, warn.message);
    assert!(
        warn_text.contains("CPU")
            && warn_text.contains("alta")
            && warn_text.contains("85"),
        "primeiro alerta deve ser aviso de CPU a 85°C: {warn_text}"
    );
    let recovered = &final_alerts[1];
    let recovered_text = format!("{} {}", recovered.title, recovered.message);
    assert!(
        recovered_text.contains("CPU")
            && recovered_text.to_lowercase().contains("normalizada")
            && recovered_text.contains("75"),
        "segundo alerta deve ser recuperação da CPU a 75°C: {recovered_text}"
    );

    running.stop().await.expect("shutdown limpo");
}

#[tokio::test]
async fn ipc_get_status_reports_health_and_temperatures() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![]));
    let power = Arc::new(ScriptedPower::new(vec![]));
    let (deps, _backends) = dependencies(
        alerts,
        telemetry.clone(),
        power,
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    wait_until(
        || telemetry.calls() >= 1,
        Duration::from_secs(3),
        "primeira amostra de telemetria",
    )
    .await;

    let mut client = connect_pipe(&running.pipe).await;
    let response = send_command(&mut client, IpcCommand::GetStatus).await;
    assert!(response.ok, "GetStatus deveria responder ok: {response:?}");
    let payload = response.payload.expect("GetStatus deve ter payload");
    assert_eq!(payload["status"], "ok", "status inicial: {payload}");
    assert_eq!(payload["cpu_temp_c"], 52.5, "CPU reportada: {payload}");
    assert_eq!(payload["gpu_temp_c"], 48.0, "GPU reportada: {payload}");
    assert!(
        payload["active_profile"].is_null(),
        "sem perfil aplicado: {payload}"
    );
    assert_eq!(payload["can_revert"], false, "sem snapshot: {payload}");

    running.stop().await.expect("shutdown limpo");
}

#[tokio::test]
async fn ipc_apply_and_revert_profile_drive_real_manager_and_state() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![]));
    let power = Arc::new(ScriptedPower::new(vec![]));
    let (deps, backends) = dependencies(
        alerts,
        telemetry,
        power,
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    let mut client = connect_pipe(&running.pipe).await;

    let response = send_command(
        &mut client,
        IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: false,
        },
    )
    .await;
    assert!(response.ok, "ApplyProfile deveria responder ok: {response:?}");
    let payload = response.payload.expect("ApplyProfile deve ter payload");
    assert_eq!(payload["profile"], "jogo", "{payload}");
    assert_eq!(payload["dry_run"], false, "{payload}");
    assert!(
        payload["actions"]
            .as_array()
            .map(|actions| !actions.is_empty())
            .unwrap_or(false),
        "ações aplicadas devem ser reportadas: {payload}"
    );

    assert_eq!(backends.power.plan().as_deref(), Some("Alto desempenho"));
    assert_eq!(
        backends.display.current_for(r"\\.\DISPLAY1"),
        Some(display_mode(r"\\.\DISPLAY1", 2560, 1440, 144))
    );
    assert_eq!(backends.process.closed(), vec!["teams".to_string()]);
    assert_eq!(backends.process.launched(), vec!["steam.exe".to_string()]);

    let status = send_command(&mut client, IpcCommand::GetStatus).await;
    assert!(status.ok, "GetStatus após apply: {status:?}");
    let status_payload = status.payload.expect("GetStatus payload");
    assert_eq!(status_payload["active_profile"], "jogo", "{status_payload}");
    assert_eq!(status_payload["can_revert"], true, "{status_payload}");

    let revert = send_command(&mut client, IpcCommand::RevertProfile).await;
    assert!(revert.ok, "RevertProfile deveria responder ok: {revert:?}");
    let revert_payload = revert.payload.expect("RevertProfile payload");
    assert_eq!(revert_payload["reverted"], true, "{revert_payload}");
    assert_eq!(backends.power.plan().as_deref(), Some("Equilibrado"));
    assert_eq!(
        backends.display.current_for(r"\\.\DISPLAY1"),
        Some(display_mode(r"\\.\DISPLAY1", 1920, 1080, 60))
    );

    let status_after = send_command(&mut client, IpcCommand::GetStatus).await;
    let status_after_payload = status_after.payload.expect("GetStatus payload");
    assert!(
        status_after_payload["active_profile"].is_null(),
        "após revert não deve haver perfil ativo: {status_after_payload}"
    );
    assert_eq!(
        status_after_payload["can_revert"], false,
        "após revert não há snapshot: {status_after_payload}"
    );

    let unknown = send_command(
        &mut client,
        IpcCommand::ApplyProfile {
            name: "inexistente".to_string(),
            dry_run: false,
        },
    )
    .await;
    assert!(!unknown.ok, "perfil desconhecido deve falhar: {unknown:?}");
    assert!(
        unknown
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("inexistente"),
        "erro deve citar o perfil desconhecido: {unknown:?}"
    );

    running.stop().await.expect("shutdown limpo");
}

#[tokio::test]
async fn ipc_reload_config_adds_profile_and_rejects_invalid_config() {
    let cfg = base_config();
    let alerts = RecordingAlerts::new();
    let telemetry = Arc::new(ScriptedTelemetry::new(vec![]));
    let power = Arc::new(ScriptedPower::new(vec![]));
    let (deps, backends) = dependencies(
        alerts,
        telemetry,
        power,
        Arc::new(StepClock::stepping_one_second()),
    );

    let running = RunningDaemon::start(&cfg, deps).await;
    let mut client = connect_pipe(&running.pipe).await;

    let apply_trabalho = send_command(
        &mut client,
        IpcCommand::ApplyProfile {
            name: "trabalho".to_string(),
            dry_run: false,
        },
    )
    .await;
    assert!(apply_trabalho.ok, "aplicar trabalho: {apply_trabalho:?}");

    let initial_list = send_command(&mut client, IpcCommand::ListProfiles).await;
    assert!(initial_list.ok, "ListProfiles inicial: {initial_list:?}");
    let initial_profiles = initial_list.payload.unwrap()["profiles"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !initial_profiles.iter().any(|name| name == "novo"),
        "perfil novo ainda não deveria existir: {initial_profiles:?}"
    );

    let mut reloaded_cfg = cfg.clone();
    reloaded_cfg.profiles.insert(
        "novo".to_string(),
        ProfileConfig {
            description: "Perfil recarregado".to_string(),
            power_plan: Some("Economia de energia".to_string()),
            displays: vec![],
            launch_apps: vec![],
            close_apps: vec![],
        },
    );
    write_config(&running.config_path, &reloaded_cfg);

    let reload = send_command(&mut client, IpcCommand::ReloadConfig).await;
    assert!(reload.ok, "ReloadConfig deveria responder ok: {reload:?}");
    let reload_payload = reload.payload.expect("ReloadConfig payload");
    assert_eq!(reload_payload["reloaded"], true, "{reload_payload}");

    let list_after = send_command(&mut client, IpcCommand::ListProfiles).await;
    let profiles_after = list_after.payload.unwrap()["profiles"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        profiles_after.iter().any(|name| name == "novo"),
        "perfil novo deve aparecer após reload: {profiles_after:?}"
    );

    let status_after_reload = send_command(&mut client, IpcCommand::GetStatus).await;
    assert_eq!(
        status_after_reload.payload.unwrap()["active_profile"],
        "trabalho",
        "reload não pode perder o perfil ativo persistido"
    );

    let apply_novo = send_command(
        &mut client,
        IpcCommand::ApplyProfile {
            name: "novo".to_string(),
            dry_run: false,
        },
    )
    .await;
    assert!(
        apply_novo.ok,
        "perfil carregado via reload deve poder ser aplicado: {apply_novo:?}"
    );
    assert_eq!(
        backends.power.plan().as_deref(),
        Some("Economia de energia")
    );

    let mut invalid_cfg = reloaded_cfg.clone();
    invalid_cfg.thermal.refresh_hz = 0;
    write_config(&running.config_path, &invalid_cfg);

    let invalid_reload = send_command(&mut client, IpcCommand::ReloadConfig).await;
    assert!(
        !invalid_reload.ok,
        "config inválida não pode ser aceita no reload: {invalid_reload:?}"
    );
    let error = invalid_reload.error.unwrap_or_default();
    assert!(
        error.contains("refresh_hz"),
        "erro deve explicar refresh_hz inválido: {error}"
    );

    let list_after_invalid = send_command(&mut client, IpcCommand::ListProfiles).await;
    let profiles_after_invalid = list_after_invalid.payload.unwrap()["profiles"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        profiles_after_invalid.iter().any(|name| name == "novo"),
        "config anterior deve permanecer ativa após reload inválido: {profiles_after_invalid:?}"
    );

    running.stop().await.expect("shutdown limpo");
}

#[test]
fn auxiliar_paths_ficam_no_diretorio_da_config() {
    let config = Path::new(r"C:\ProgramData\pc-guard\config.toml");
    assert_eq!(
        state_path_for(config),
        PathBuf::from(r"C:\ProgramData\pc-guard\state.json")
    );
    assert_eq!(
        alert_queue_path_for(config),
        PathBuf::from(r"C:\ProgramData\pc-guard\alert-queue.json")
    );

    let relative = Path::new("config.toml");
    assert_eq!(state_path_for(relative), PathBuf::from("state.json"));
    assert_eq!(
        alert_queue_path_for(relative),
        PathBuf::from("alert-queue.json")
    );
}
