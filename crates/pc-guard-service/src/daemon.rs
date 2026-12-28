use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use pc_guard_core::config::AppConfig;
use pc_guard_core::ports::{
    Alert, AlertSink, PowerEvent, ProfileBackend, Telemetry, TelemetrySource,
};
use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_core::state::StateStore;
use pc_guard_core::thermal::{
    FanComponent, FanSample, ThermalEngine, ThermalEvaluation, ThermalEvent, ThermalSample,
    ThermalSeverity,
};
use pc_guard_ipc::{serve_connection, NamedPipeListener, RequestHandler};
use pc_guard_profiles::{DisplayBackend, PowerBackend, ProcessBackend, ProfileManager};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::paths::{alert_queue_path_for, state_path_for};

pub trait PowerMonitor: Send + Sync {
    fn poll(&self, event_ids: &[u32]) -> Result<Vec<PowerEvent>>;
    fn acknowledge(&self, record_id: u64);
}

pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
}

pub trait AlertSinkFactory: Send + Sync {
    fn build(&self, config: &AppConfig) -> Result<Arc<dyn AlertSink>>;
}

pub struct FixedAlertSinkFactory {
    sink: Arc<dyn AlertSink>,
}

impl FixedAlertSinkFactory {
    pub fn new(sink: Arc<dyn AlertSink>) -> Self {
        Self { sink }
    }
}

impl AlertSinkFactory for FixedAlertSinkFactory {
    fn build(&self, _config: &AppConfig) -> Result<Arc<dyn AlertSink>> {
        Ok(Arc::clone(&self.sink))
    }
}

#[derive(Debug, Clone)]
pub struct DaemonOptions {
    pub config_path: PathBuf,
    pub pipe_name: String,
}

impl DaemonOptions {
    pub fn new(config_path: impl Into<PathBuf>) -> Self {
        Self {
            config_path: config_path.into(),
            pipe_name: crate::paths::default_pipe_name(),
        }
    }
}

pub struct DaemonDependencies {
    pub power: Arc<dyn PowerMonitor>,
    pub telemetry: Arc<dyn TelemetrySource>,
    pub alerts: Arc<dyn AlertSinkFactory>,
    pub power_backend: Arc<dyn PowerBackend>,
    pub display_backend: Arc<dyn DisplayBackend>,
    pub process_backend: Arc<dyn ProcessBackend>,
    pub clock: Arc<dyn Clock>,
}

#[cfg(windows)]
impl DaemonDependencies {
    /// Monta as dependências reais do serviço no Windows.
    pub fn system(config: &AppConfig, config_path: &Path) -> Result<Self> {
        use pc_guard_profiles::{
            WindowsDisplayBackend, WindowsPowerBackend, WindowsProcessBackend,
        };
        use pc_guard_telemetry::{TelemetryCollector, TelemetryConfig};

        use crate::sink::SystemAlertSinkFactory;

        let telemetry = TelemetryCollector::new(TelemetryConfig::default())
            .context("falha ao criar coletor de telemetria")?;

        Ok(Self {
            power: Arc::new(WindowsPowerMonitor::new(config.power.event_ids.clone())),
            telemetry: Arc::new(telemetry),
            alerts: Arc::new(SystemAlertSinkFactory::new(alert_queue_path_for(
                config_path,
            ))),
            power_backend: Arc::new(WindowsPowerBackend::new()),
            display_backend: Arc::new(WindowsDisplayBackend::new()),
            process_backend: Arc::new(WindowsProcessBackend::new()),
            clock: Arc::new(SystemClock::new()),
        })
    }
}

/// Monitor real de eventos de energia sobre o log de eventos do Windows.
#[cfg(windows)]
pub struct WindowsPowerMonitor {
    state: Mutex<WindowsPowerMonitorState>,
}

#[cfg(windows)]
struct WindowsPowerMonitorState {
    event_ids: Vec<u32>,
    reader: pc_guard_power::PowerEventReader,
}

#[cfg(windows)]
impl WindowsPowerMonitor {
    pub fn new(event_ids: Vec<u32>) -> Self {
        let reader = pc_guard_power::PowerEventReader::from_last_processed(
            Box::new(pc_guard_power::WindowsEventLog::new(
                "System",
                event_ids.clone(),
            )),
            0,
        )
        .with_event_ids(event_ids.clone());
        Self {
            state: Mutex::new(WindowsPowerMonitorState { event_ids, reader }),
        }
    }
}

#[cfg(windows)]
impl PowerMonitor for WindowsPowerMonitor {
    fn poll(&self, event_ids: &[u32]) -> Result<Vec<PowerEvent>> {
        use pc_guard_core::ports::PowerEventSource;

        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.event_ids != event_ids {
            let cursor = state.reader.last_processed();
            state.reader = pc_guard_power::PowerEventReader::from_last_processed(
                Box::new(pc_guard_power::WindowsEventLog::new(
                    "System",
                    event_ids.to_vec(),
                )),
                cursor,
            )
            .with_event_ids(event_ids.to_vec());
            state.event_ids = event_ids.to_vec();
        }
        state.reader.poll_power_events()
    }

    fn acknowledge(&self, record_id: u64) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.reader.acknowledge(record_id);
    }
}

#[derive(Clone)]
pub struct ShutdownHandle {
    shutdown_tx: watch::Sender<bool>,
}

impl ShutdownHandle {
    pub fn shutdown(&self) {
        self.shutdown_tx.send_replace(true);
    }
}

struct RuntimeConfig {
    config: AppConfig,
    generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Ok,
    Alert,
}

impl Health {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Alert => "alert",
        }
    }
}

struct DaemonStatus {
    telemetry: Option<Telemetry>,
    health: Health,
}

impl Default for DaemonStatus {
    fn default() -> Self {
        Self {
            telemetry: None,
            health: Health::Ok,
        }
    }
}

struct DaemonInner {
    config_path: PathBuf,
    pipe_name: String,
    config_tx: watch::Sender<Arc<RuntimeConfig>>,
    shutdown_tx: watch::Sender<bool>,
    profiles: RwLock<Arc<ProfileManager>>,
    thermal: Mutex<ThermalEngine>,
    alerts: RwLock<Arc<dyn AlertSink>>,
    status: Mutex<DaemonStatus>,
    state_lock: Mutex<()>,
    state_store: StateStore,
    power: Arc<dyn PowerMonitor>,
    telemetry: Arc<dyn TelemetrySource>,
    alerts_factory: Arc<dyn AlertSinkFactory>,
    power_backend: Arc<dyn PowerBackend>,
    display_backend: Arc<dyn DisplayBackend>,
    process_backend: Arc<dyn ProcessBackend>,
    clock: Arc<dyn Clock>,
}

pub struct Daemon {
    inner: Arc<DaemonInner>,
}

impl Daemon {
    pub fn new(options: DaemonOptions, deps: DaemonDependencies) -> Result<Self> {
        let config = AppConfig::load(&options.config_path).with_context(|| {
            format!(
                "falha ao carregar configuração '{}'",
                options.config_path.display()
            )
        })?;
        let state_store = StateStore::new(state_path_for(&options.config_path));
        let alerts = deps
            .alerts
            .build(&config)
            .context("falha ao preparar sink de alertas")?;
        let profiles = ProfileManager::from_config(
            &config,
            Arc::clone(&deps.power_backend),
            Arc::clone(&deps.display_backend),
            Arc::clone(&deps.process_backend),
        )
        .with_state_store(state_store.clone());
        let thermal = ThermalEngine::new(config.thermal.clone());
        let (config_tx, _) = watch::channel(Arc::new(RuntimeConfig {
            config,
            generation: 0,
        }));
        let (shutdown_tx, _) = watch::channel(false);

        let inner = DaemonInner {
            config_path: options.config_path,
            pipe_name: options.pipe_name,
            config_tx,
            shutdown_tx,
            profiles: RwLock::new(Arc::new(profiles)),
            thermal: Mutex::new(thermal),
            alerts: RwLock::new(alerts),
            status: Mutex::new(DaemonStatus::default()),
            state_lock: Mutex::new(()),
            state_store,
            power: deps.power,
            telemetry: deps.telemetry,
            alerts_factory: deps.alerts,
            power_backend: deps.power_backend,
            display_backend: deps.display_backend,
            process_backend: deps.process_backend,
            clock: deps.clock,
        };
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            shutdown_tx: self.inner.shutdown_tx.clone(),
        }
    }

    pub async fn run(self) -> Result<()> {
        let inner = self.inner;
        let mut shutdown_rx = inner.shutdown_tx.subscribe();
        let listener = NamedPipeListener::bind(&inner.pipe_name)
            .with_context(|| format!("falha ao abrir Named Pipe '{}'", inner.pipe_name))?;
        let handler = Arc::new(IpcHandler {
            inner: Arc::clone(&inner),
        });

        let mut tasks = JoinSet::new();
        tasks.spawn(thermal_loop(Arc::clone(&inner)));
        tasks.spawn(power_loop(Arc::clone(&inner)));
        tasks.spawn(ipc_loop(listener, handler, Arc::clone(&inner)));

        let mut result: Result<()> = Ok(());
        loop {
            tokio::select! {
                _ = wait_for_shutdown(&mut shutdown_rx) => break,
                joined = tasks.join_next() => {
                    match joined {
                        Some(Ok(Ok(()))) => {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                            result = Err(anyhow!("tarefa interna do daemon encerrou inesperadamente"));
                            break;
                        }
                        Some(Ok(Err(err))) => {
                            result = Err(err);
                            break;
                        }
                        Some(Err(err)) => {
                            result = Err(anyhow!("tarefa interna do daemon falhou: {err}"));
                            break;
                        }
                        None => break,
                    }
                }
            }
        }

        inner.shutdown_tx.send_replace(true);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !tasks.is_empty() {
            match tokio::time::timeout_at(deadline, tasks.join_next()).await {
                Ok(Some(Ok(Ok(())))) => {}
                Ok(Some(Ok(Err(err)))) => {
                    if result.is_ok() {
                        result = Err(err);
                    }
                }
                Ok(Some(Err(err))) => {
                    if result.is_ok() {
                        result = Err(anyhow!("tarefa interna falhou no encerramento: {err}"));
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                    if result.is_ok() {
                        result = Err(anyhow!("timeout aguardando tarefas internas encerrarem"));
                    }
                    break;
                }
            }
        }

        result
    }
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        let done = *rx.borrow();
        if done {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn thermal_loop(inner: Arc<DaemonInner>) -> Result<()> {
    let mut config_rx = inner.config_tx.subscribe();
    let mut shutdown_rx = inner.shutdown_tx.subscribe();
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let runtime = config_rx.borrow().clone();
        let tick_inner = Arc::clone(&inner);
        let tick_runtime = Arc::clone(&runtime);
        if let Err(err) =
            tokio::task::spawn_blocking(move || thermal_tick(&tick_inner, &tick_runtime)).await
        {
            tracing::warn!(error = %err, "tarefa do ciclo térmico falhou");
        }
        if *shutdown_rx.borrow() {
            break;
        }
        let hz = runtime.config.thermal.refresh_hz.max(1) as f64;
        let interval = Duration::from_secs_f64(1.0 / hz);
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            changed = config_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = tokio::time::sleep(interval) => {}
        }
    }
    Ok(())
}

fn thermal_tick(inner: &DaemonInner, runtime: &RuntimeConfig) {
    let telemetry = match inner.telemetry.sample() {
        Ok(telemetry) => telemetry,
        Err(err) => {
            tracing::warn!(error = %format!("{err:#}"), "falha ao amostrar telemetria");
            return;
        }
    };
    let at = inner.clock.now();
    let fans: Vec<FanSample> = telemetry
        .fan_rpms
        .iter()
        .enumerate()
        .map(|(index, rpm)| FanSample {
            id: format!("fan-{index}"),
            component: FanComponent::System,
            rpm: *rpm,
        })
        .collect();
    let sample = ThermalSample::new(at, telemetry.cpu_temp_c, telemetry.gpu_temp_c, fans);
    let evaluation = {
        let mut engine = inner
            .thermal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        engine.evaluate(&sample)
    };
    let alerting = evaluation.cpu.severity != ThermalSeverity::Normal
        || evaluation.gpu.severity != ThermalSeverity::Normal
        || evaluation.fans.iter().any(|fan| fan.zero_rpm);
    {
        let mut status = inner
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        status.telemetry = Some(telemetry.clone());
        status.health = if alerting { Health::Alert } else { Health::Ok };
    }
    send_thermal_alerts(inner, runtime, &evaluation, &telemetry);
}

fn send_thermal_alerts(
    inner: &DaemonInner,
    runtime: &RuntimeConfig,
    evaluation: &ThermalEvaluation,
    telemetry: &Telemetry,
) {
    let sink = {
        let guard = inner
            .alerts
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&guard)
    };
    let thermal = &runtime.config.thermal;
    for (label, component, temp, warn_c, crit_c) in [
        (
            "CPU",
            &evaluation.cpu,
            telemetry.cpu_temp_c,
            thermal.cpu_warn_c,
            thermal.cpu_crit_c,
        ),
        (
            "GPU",
            &evaluation.gpu,
            telemetry.gpu_temp_c,
            thermal.gpu_warn_c,
            thermal.gpu_crit_c,
        ),
    ] {
        let Some(event) = component.event else {
            continue;
        };
        let temp_text = temp
            .map(|value| format!("{value:.1}°C"))
            .unwrap_or_else(|| "temperatura desconhecida".to_string());
        let alert = match event {
            ThermalEvent::Warn => Alert {
                title: format!("Temperatura alta ({label})"),
                message: format!(
                    "{label} em {temp_text} (aviso a partir de {warn_c:.1}°C)."
                ),
            },
            ThermalEvent::Crit => Alert {
                title: format!("Temperatura crítica ({label})"),
                message: format!(
                    "{label} em {temp_text} (crítico a partir de {crit_c:.1}°C)."
                ),
            },
            ThermalEvent::Recovered => Alert {
                title: format!("Temperatura normalizada ({label})"),
                message: format!(
                    "{label} voltou a {temp_text}, abaixo do limite de aviso com histerese."
                ),
            },
        };
        send_alert(&sink, &alert);
    }
    for fan in &evaluation.fans {
        if fan.alert {
            let alert = Alert {
                title: "Ventoinha parada".to_string(),
                message: format!(
                    "Ventoinha '{}' com 0 RPM em temperatura alta por {} ciclo(s) consecutivo(s).",
                    fan.id, fan.consecutive_cycles
                ),
            };
            send_alert(&sink, &alert);
        }
    }
}

fn send_alert(sink: &Arc<dyn AlertSink>, alert: &Alert) {
    if let Err(err) = sink.send(alert) {
        tracing::warn!(
            title = %alert.title,
            error = %format!("{err:#}"),
            "falha ao enviar alerta"
        );
    }
}

async fn power_loop(inner: Arc<DaemonInner>) -> Result<()> {
    let mut config_rx = inner.config_tx.subscribe();
    let mut shutdown_rx = inner.shutdown_tx.subscribe();
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let runtime = config_rx.borrow().clone();
        if runtime.config.power.enabled {
            let poll_inner = Arc::clone(&inner);
            let poll_runtime = Arc::clone(&runtime);
            if let Err(err) = tokio::task::spawn_blocking(move || {
                process_power_poll(&poll_inner, &poll_runtime)
            })
            .await
            {
                tracing::warn!(error = %err, "tarefa de eventos de energia falhou");
            }
        }
        if *shutdown_rx.borrow() {
            break;
        }
        let interval = Duration::from_secs(runtime.config.power.poll_interval_secs.max(1));
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            changed = config_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = tokio::time::sleep(interval) => {}
        }
    }
    Ok(())
}

fn process_power_poll(inner: &DaemonInner, runtime: &RuntimeConfig) {
    let event_ids = &runtime.config.power.event_ids;
    if event_ids.is_empty() {
        return;
    }
    let events = match inner.power.poll(event_ids) {
        Ok(events) => events,
        Err(err) => {
            tracing::warn!(
                error = %format!("{err:#}"),
                "falha ao consultar eventos de energia"
            );
            return;
        }
    };

    let sink = {
        let guard = inner
            .alerts
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&guard)
    };

    for event in events {
        {
            let _state_guard = inner
                .state_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let state = match inner.state_store.load() {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "falha ao carregar estado antes de processar evento de energia"
                    );
                    return;
                }
            };
            if StateStore::is_power_record_duplicate(&state, event.record_id) {
                inner.power.acknowledge(event.record_id);
                continue;
            }
        }
        let alert = power_event_alert(&event);
        match sink.send(&alert) {
            Ok(()) => {
                let _state_guard = inner
                    .state_lock
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let mut state = match inner.state_store.load() {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "falha ao recarregar estado antes de persistir cursor de energia"
                        );
                        break;
                    }
                };
                match inner
                    .state_store
                    .mark_power_record_processed(&mut state, event.record_id)
                {
                    Ok(_) => inner.power.acknowledge(event.record_id),
                    Err(err) => {
                        tracing::warn!(
                            record_id = event.record_id,
                            error = %err,
                            "falha ao persistir cursor de evento de energia"
                        );
                        break;
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    record_id = event.record_id,
                    error = %format!("{err:#}"),
                    "falha ao enviar alerta de energia; evento será tentado novamente"
                );
                break;
            }
        }
    }
}

fn power_event_alert(event: &PowerEvent) -> Alert {
    let label = match event.event_id {
        41 => "evento 41 (Kernel-Power)".to_string(),
        6008 => "evento 6008 (EventLog)".to_string(),
        other => format!("evento {other}"),
    };
    let detail = if event.message.trim().is_empty() {
        "sem descrição".to_string()
    } else {
        event.message.trim().to_string()
    };
    Alert {
        title: format!("Queda de energia ou reinício inesperado ({label})"),
        message: format!(
            "Registro {} em {}: {detail}",
            event.record_id,
            event.timestamp.to_rfc3339()
        ),
    }
}

struct IpcHandler {
    inner: Arc<DaemonInner>,
}

impl RequestHandler for IpcHandler {
    fn handle(&self, request: IpcRequest) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>> {
        let inner = Arc::clone(&self.inner);
        let fallback_request = request.clone();
        Box::pin(async move {
            match tokio::task::spawn_blocking(move || handle_request(&inner, request)).await {
                Ok(response) => response,
                Err(err) => IpcResponse::error(
                    &fallback_request,
                    format!("falha interna ao atender requisição IPC: {err}"),
                ),
            }
        })
    }
}

fn handle_request(inner: &DaemonInner, request: IpcRequest) -> IpcResponse {
    let outcome: Result<Option<Value>> = match &request.command {
        IpcCommand::GetStatus => get_status(inner).map(Some),
        IpcCommand::ListProfiles => list_profiles(inner).map(Some),
        IpcCommand::ApplyProfile { name, dry_run } => {
            apply_profile(inner, name, *dry_run).map(Some)
        }
        IpcCommand::RevertProfile => revert_profile(inner).map(Some),
        IpcCommand::ReloadConfig => reload_config(inner).map(Some),
        IpcCommand::SendTestAlert { message } => {
            send_test_alert(inner, message.clone()).map(Some)
        }
    };
    match outcome {
        Ok(payload) => IpcResponse::success(&request, payload),
        Err(err) => IpcResponse::error(&request, format!("{err:#}")),
    }
}

fn get_status(inner: &DaemonInner) -> Result<Value> {
    let manager = current_profiles(inner);
    let status = {
        let guard = inner
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        DaemonStatus {
            telemetry: guard.telemetry.clone(),
            health: guard.health,
        }
    };
    let telemetry = status.telemetry;
    let active_profile = manager.active_profile();
    let can_revert = manager.last_snapshot().is_some();
    Ok(json!({
        "status": status.health.as_str(),
        "health": status.health.as_str(),
        "cpu_temp_c": telemetry.as_ref().and_then(|value| value.cpu_temp_c),
        "gpu_temp_c": telemetry.as_ref().and_then(|value| value.gpu_temp_c),
        "fan_rpms": telemetry.as_ref().map(|value| value.fan_rpms.clone()).unwrap_or_default(),
        "active_profile": active_profile,
        "can_revert": can_revert,
    }))
}

fn list_profiles(inner: &DaemonInner) -> Result<Value> {
    let manager = current_profiles(inner);
    let profiles = manager.list_profiles()?;
    Ok(json!({ "profiles": profiles }))
}

fn apply_profile(inner: &DaemonInner, name: &str, dry_run: bool) -> Result<Value> {
    let _state_guard = inner
        .state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manager = current_profiles(inner);
    let report = manager.apply_profile(name, dry_run)?;
    Ok(json!({
        "profile": name,
        "dry_run": report.dry_run,
        "actions": report.actions,
    }))
}

fn revert_profile(inner: &DaemonInner) -> Result<Value> {
    let _state_guard = inner
        .state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manager = current_profiles(inner);
    manager.revert_last()?;
    Ok(json!({ "reverted": true }))
}

fn send_test_alert(inner: &DaemonInner, message: Option<String>) -> Result<Value> {
    let text = message
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Alerta de teste do pc-guard".to_string());
    let alert = Alert {
        title: "Teste do pc-guard".to_string(),
        message: text.clone(),
    };
    let sink = {
        let guard = inner
            .alerts
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&guard)
    };
    sink.send(&alert)?;
    Ok(json!({ "sent": true, "message": text }))
}

fn reload_config(inner: &DaemonInner) -> Result<Value> {
    let new_config = AppConfig::load(&inner.config_path).with_context(|| {
        format!(
            "falha ao recarregar configuração '{}'",
            inner.config_path.display()
        )
    })?;
    let new_alerts = inner
        .alerts_factory
        .build(&new_config)
        .context("falha ao preparar sink de alertas na recarga")?;
    let new_manager = {
        let _state_guard = inner
            .state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ProfileManager::from_config(
            &new_config,
            Arc::clone(&inner.power_backend),
            Arc::clone(&inner.display_backend),
            Arc::clone(&inner.process_backend),
        )
        .with_state_store(inner.state_store.clone())
    };
    let new_thermal = ThermalEngine::new(new_config.thermal.clone());
    let profile_names: Vec<String> = new_config.profiles.keys().cloned().collect();

    {
        let mut profiles = inner
            .profiles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *profiles = Arc::new(new_manager);
    }
    {
        let mut thermal = inner
            .thermal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *thermal = new_thermal;
    }
    {
        let mut alerts = inner
            .alerts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *alerts = new_alerts;
    }
    let generation = inner
        .config_tx
        .borrow()
        .generation
        .saturating_add(1);
    inner.config_tx.send_replace(Arc::new(RuntimeConfig {
        config: new_config,
        generation,
    }));

    Ok(json!({
        "reloaded": true,
        "profiles": profile_names,
    }))
}

fn current_profiles(inner: &DaemonInner) -> Arc<ProfileManager> {
    let guard = inner
        .profiles
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(&guard)
}

async fn ipc_loop(
    listener: NamedPipeListener,
    handler: Arc<IpcHandler>,
    inner: Arc<DaemonInner>,
) -> Result<()> {
    let mut shutdown_rx = inner.shutdown_tx.subscribe();
    let (connection_tx, mut connection_rx) = tokio::sync::mpsc::unbounded_channel();

    // O accept fica numa tarefa própria: cancelar `NamedPipeListener::accept`
    // no meio de um select descartaria a instância pendente do pipe.
    let mut accept_task = tokio::spawn(async move {
        let mut listener = listener;
        loop {
            match listener.accept().await {
                Ok(connection) => {
                    if connection_tx.send(connection).is_err() {
                        return Ok(());
                    }
                }
                Err(err) => return Err(err),
            }
        }
    });

    let mut connections: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    let mut accept_done = false;
    let mut loop_result: Result<()> = Ok(());

    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            accepted = &mut accept_task => {
                accept_done = true;
                loop_result = match accepted {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(err)) => Err(anyhow!("falha no listener IPC: {err}")),
                    Err(err) => Err(anyhow!("tarefa do listener IPC falhou: {err}")),
                };
                break;
            }
            connection = connection_rx.recv() => {
                match connection {
                    Some(connection) => {
                        let handler = Arc::clone(&handler);
                        connections.push(tokio::spawn(async move {
                            if let Err(err) = serve_connection(connection, handler).await {
                                tracing::debug!(error = %err, "conexão IPC encerrada com erro");
                            }
                        }));
                        connections.retain(|handle| !handle.is_finished());
                    }
                    None => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(2)) => {
                connections.retain(|handle| !handle.is_finished());
            }
        }
    }

    if !accept_done {
        accept_task.abort();
        let _ = accept_task.await;
    }
    for handle in connections {
        handle.abort();
        let _ = handle.await;
    }

    loop_result
}
