use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use pc_guard_core::config::{AppConfig, ThermalConfig};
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
use pc_guard_modes::session::SessionJobKind;
use pc_guard_profiles::{DisplayBackend, PowerBackend, ProcessBackend, ProfileManager};

use crate::session::SessionBroker;
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::paths::{
    alert_queue_path_for, default_allowed_user_sid, default_config_path, default_pipe_name,
    state_path_for,
};
use crate::sink::ManagedAlertSink;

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
    fn build(&self, config: &AppConfig) -> Result<Arc<dyn ManagedAlertSink>>;
}

struct PlainManagedSink {
    inner: Arc<dyn AlertSink>,
}

impl AlertSink for PlainManagedSink {
    fn send(&self, alert: &Alert) -> Result<()> {
        self.inner.send(alert)
    }
}

impl ManagedAlertSink for PlainManagedSink {}

pub struct FixedAlertSinkFactory {
    sink: Arc<dyn ManagedAlertSink>,
}

impl FixedAlertSinkFactory {
    pub fn new(sink: Arc<dyn AlertSink>) -> Self {
        Self {
            sink: Arc::new(PlainManagedSink { inner: sink }),
        }
    }

    pub fn from_managed(sink: Arc<dyn ManagedAlertSink>) -> Self {
        Self { sink }
    }
}

impl AlertSinkFactory for FixedAlertSinkFactory {
    fn build(&self, _config: &AppConfig) -> Result<Arc<dyn ManagedAlertSink>> {
        Ok(Arc::clone(&self.sink))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonOptions {
    pub config_path: PathBuf,
    pub pipe_name: String,
    pub allowed_user_sid: Option<String>,
}

impl DaemonOptions {
    pub fn new(config_path: impl Into<PathBuf>) -> Self {
        Self {
            config_path: config_path.into(),
            ..Self::from_env_defaults()
        }
    }

    pub fn from_env_defaults() -> Self {
        Self {
            config_path: default_config_path(),
            pipe_name: default_pipe_name(),
            allowed_user_sid: default_allowed_user_sid(),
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
        let last_power_record_id = initial_power_cursor_from_state(config_path);

        Ok(Self {
            power: Arc::new(WindowsPowerMonitor::new(
                config.power.event_ids.clone(),
                last_power_record_id,
            )),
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

/// Lê o último `EventRecordID` de energia persistido em `state.json`.
#[cfg(windows)]
fn initial_power_cursor_from_state(config_path: &Path) -> u64 {
    match StateStore::new(state_path_for(config_path)).load() {
        Ok(state) => state.last_power_record_id.unwrap_or(0),
        Err(err) => {
            tracing::warn!(
                error = %err,
                "falha ao carregar estado para o cursor inicial de energia; iniciando de 0"
            );
            0
        }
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
    pub fn new(event_ids: Vec<u32>, last_processed: u64) -> Self {
        let reader = pc_guard_power::PowerEventReader::from_last_processed(
            Box::new(pc_guard_power::WindowsEventLog::new(
                "System",
                event_ids.clone(),
            )),
            last_processed,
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
    degraded_sources: Vec<String>,
}

impl Default for DaemonStatus {
    fn default() -> Self {
        Self {
            telemetry: None,
            health: Health::Ok,
            degraded_sources: Vec::new(),
        }
    }
}

struct ThermalState {
    engine: ThermalEngine,
    config: ThermalConfig,
}

#[derive(Debug, Default)]
struct PowerCursorState {
    last_acked_power_record_id: Option<u64>,
    pending_persist: Option<u64>,
}

struct DaemonInner {
    config_path: PathBuf,
    pipe_name: String,
    allowed_user_sid: Option<String>,
    config_tx: watch::Sender<Arc<RuntimeConfig>>,
    shutdown_tx: watch::Sender<bool>,
    profiles: RwLock<Arc<ProfileManager>>,
    thermal: Mutex<ThermalState>,
    alerts: RwLock<Arc<dyn ManagedAlertSink>>,
    status: Mutex<DaemonStatus>,
    state_lock: Mutex<()>,
    state_store: StateStore,
    power_cursor: Mutex<PowerCursorState>,
    power: Arc<dyn PowerMonitor>,
    telemetry: Arc<dyn TelemetrySource>,
    alerts_factory: Arc<dyn AlertSinkFactory>,
    power_backend: Arc<dyn PowerBackend>,
    display_backend: Arc<dyn DisplayBackend>,
    process_backend: Arc<dyn ProcessBackend>,
    clock: Arc<dyn Clock>,
    session: SessionBroker,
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
        let initial_power_cursor = match state_store.load() {
            Ok(mut state) => {
                if state.active_profile.as_deref() == Some("parsec") {
                    state.active_profile = None;
                    if let Err(err) = state_store.save(&state) {
                        tracing::warn!(
                            error = %err,
                            "falha ao limpar active_profile=parsec legado"
                        );
                    }
                }
                state.last_power_record_id
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "falha ao carregar estado inicial do cursor de energia"
                );
                None
            }
        };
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
        let thermal_config = config.thermal.clone();
        let thermal = ThermalState {
            engine: ThermalEngine::new(thermal_config.clone()),
            config: thermal_config,
        };
        let (config_tx, _) = watch::channel(Arc::new(RuntimeConfig {
            config,
            generation: 0,
        }));
        let (shutdown_tx, _) = watch::channel(false);

        let inner = DaemonInner {
            config_path: options.config_path,
            pipe_name: options.pipe_name,
            allowed_user_sid: options.allowed_user_sid,
            config_tx,
            shutdown_tx,
            profiles: RwLock::new(Arc::new(profiles)),
            thermal: Mutex::new(thermal),
            alerts: RwLock::new(alerts),
            status: Mutex::new(DaemonStatus::default()),
            state_lock: Mutex::new(()),
            state_store,
            power_cursor: Mutex::new(PowerCursorState {
                last_acked_power_record_id: initial_power_cursor,
                pending_persist: None,
            }),
            power: deps.power,
            telemetry: deps.telemetry,
            alerts_factory: deps.alerts,
            power_backend: deps.power_backend,
            display_backend: deps.display_backend,
            process_backend: deps.process_backend,
            clock: deps.clock,
            session: SessionBroker::new(),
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
        let listener = NamedPipeListener::bind_with_allowed_user(
            &inner.pipe_name,
            inner.allowed_user_sid.as_deref(),
        )
        .with_context(|| format!("falha ao abrir Named Pipe '{}'", inner.pipe_name))?;
        let handler = Arc::new(IpcHandler {
            inner: Arc::clone(&inner),
        });

        let mut tasks = JoinSet::new();
        tasks.spawn(thermal_loop(Arc::clone(&inner)));
        tasks.spawn(power_loop(Arc::clone(&inner)));
        tasks.spawn(ipc_loop(listener, handler, Arc::clone(&inner)));
        tasks.spawn(parsec_loop(Arc::clone(&inner)));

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
        if let Err(err) = tokio::task::spawn_blocking(move || thermal_tick(&tick_inner)).await {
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

fn thermal_tick(inner: &DaemonInner) {
    let telemetry = match inner.telemetry.sample() {
        Ok(telemetry) => telemetry,
        Err(err) => {
            let reason = format!("{err:#}");
            tracing::warn!(error = %reason, "falha ao amostrar telemetria");
            let mut status = inner
                .status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            status.degraded_sources = vec![format!("telemetria: {reason}")];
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
    let (evaluation, thermal_config) = {
        let mut thermal = inner
            .thermal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let evaluation = thermal.engine.evaluate(&sample);
        (evaluation, thermal.config.clone())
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
        status.degraded_sources = telemetry_degraded_sources(&telemetry);
    }
    send_thermal_alerts(inner, &thermal_config, &evaluation, &telemetry);
}

fn telemetry_degraded_sources(telemetry: &Telemetry) -> Vec<String> {
    let mut sources = Vec::new();
    if telemetry.cpu_temp_c.is_none() {
        sources.push("telemetria: temperatura da CPU indisponível".to_string());
    }
    if telemetry.gpu_temp_c.is_none() {
        sources.push("telemetria: temperatura da GPU indisponível".to_string());
    }
    sources
}

fn send_thermal_alerts(
    inner: &DaemonInner,
    thermal: &ThermalConfig,
    evaluation: &ThermalEvaluation,
    telemetry: &Telemetry,
) {
    let sink = current_alerts(inner);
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
                message: format!("{label} em {temp_text} (aviso a partir de {warn_c:.1}°C)."),
            },
            ThermalEvent::Crit => Alert {
                title: format!("Temperatura crítica ({label})"),
                message: format!("{label} em {temp_text} (crítico a partir de {crit_c:.1}°C)."),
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

fn send_alert(sink: &Arc<dyn ManagedAlertSink>, alert: &Alert) {
    if let Err(err) = sink.send(alert) {
        tracing::warn!(
            title = %alert.title,
            error = %format!("{err:#}"),
            "falha ao enviar alerta"
        );
    }
}

fn current_alerts(inner: &DaemonInner) -> Arc<dyn ManagedAlertSink> {
    let guard = inner
        .alerts
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(&guard)
}

async fn power_loop(inner: Arc<DaemonInner>) -> Result<()> {
    let mut config_rx = inner.config_tx.subscribe();
    let mut shutdown_rx = inner.shutdown_tx.subscribe();
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let runtime = config_rx.borrow().clone();
        let poll_inner = Arc::clone(&inner);
        let poll_runtime = Arc::clone(&runtime);
        if let Err(err) = tokio::task::spawn_blocking(move || {
            drain_alert_queue(&poll_inner);
            if poll_runtime.config.power.enabled {
                process_power_poll(&poll_inner, &poll_runtime);
            } else {
                retry_pending_power_cursor_persist(&poll_inner);
            }
        })
        .await
        {
            tracing::warn!(error = %err, "tarefa do ciclo de energia/alertas falhou");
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

fn drain_alert_queue(inner: &DaemonInner) {
    let sink = current_alerts(inner);
    match sink.drain_queue() {
        Ok(drained) if drained > 0 => {
            tracing::info!(
                drained,
                pending = sink.pending_alerts(),
                "fila offline de alertas drenada"
            );
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(
                error = %format!("{err:#}"),
                "falha ao drenar fila offline de alertas; nova tentativa no próximo ciclo"
            );
        }
    }
}

fn retry_pending_power_cursor_persist(inner: &DaemonInner) {
    if let Err(err) = persist_pending_power_cursor(inner) {
        tracing::warn!(
            error = %format!("{err:#}"),
            "falha ao persistir cursor pendente de energia; nova tentativa no próximo ciclo"
        );
    }
}

fn persist_pending_power_cursor(inner: &DaemonInner) -> Result<()> {
    let pending = {
        let cursor = inner
            .power_cursor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cursor.pending_persist
    };
    let Some(record_id) = pending else {
        return Ok(());
    };

    let _state_guard = inner
        .state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut state = inner.state_store.load()?;
    state.last_power_record_id = Some(record_id);
    inner.state_store.save(&state)?;
    drop(_state_guard);

    let mut cursor = inner
        .power_cursor
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cursor.pending_persist == Some(record_id) {
        cursor.pending_persist = None;
    }
    Ok(())
}

fn process_power_poll(inner: &DaemonInner, runtime: &RuntimeConfig) {
    retry_pending_power_cursor_persist(inner);

    let event_ids = &runtime.config.power.event_ids;
    if event_ids.is_empty() {
        return;
    }
    let mut events = match inner.power.poll(event_ids) {
        Ok(events) => events,
        Err(err) => {
            tracing::warn!(
                error = %format!("{err:#}"),
                "falha ao consultar eventos de energia"
            );
            return;
        }
    };
    if events.is_empty() {
        return;
    }
    events.sort_by_key(|event| event.record_id);

    let previous_cursor = {
        let cursor = inner
            .power_cursor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cursor.last_acked_power_record_id
    };
    if previous_cursor
        .is_some_and(|previous| events.iter().any(|event| event.record_id <= previous))
    {
        tracing::warn!(
            previous = previous_cursor,
            first = events.first().map(|event| event.record_id),
            "numeração do canal System reiniciada; resetando cursor de energia"
        );
        let mut cursor = inner
            .power_cursor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cursor.last_acked_power_record_id = None;
        cursor.pending_persist = None;
    }

    let sink = current_alerts(inner);

    for event in events {
        let already_processed = {
            let cursor = inner
                .power_cursor
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cursor
                .last_acked_power_record_id
                .is_some_and(|last| event.record_id <= last)
        };
        if already_processed {
            inner.power.acknowledge(event.record_id);
            continue;
        }

        let alert = power_event_alert(&event);
        match sink.send(&alert) {
            Ok(()) => {
                {
                    let mut cursor = inner
                        .power_cursor
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    cursor.last_acked_power_record_id = Some(event.record_id);
                    cursor.pending_persist = Some(event.record_id);
                }
                inner.power.acknowledge(event.record_id);
                if let Err(err) = persist_pending_power_cursor(inner) {
                    tracing::warn!(
                        record_id = event.record_id,
                        error = %format!("{err:#}"),
                        "falha ao persistir cursor de evento de energia; mantido em memória para nova tentativa"
                    );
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
    fn handle(
        &self,
        request: IpcRequest,
    ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>> {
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
        IpcCommand::ApplyProfile {
            name,
            dry_run,
            force,
        } => apply_profile(inner, name, *dry_run, *force).map(Some),
        IpcCommand::RevertProfile => revert_profile(inner).map(Some),
        IpcCommand::ReloadConfig => reload_config(inner).map(Some),
        IpcCommand::SendTestAlert { message } => send_test_alert(inner, message.clone()).map(Some),
        IpcCommand::SessionHello => {
            inner.session.hello();
            Ok(Some(json!({ "ok": true })))
        }
        IpcCommand::SessionPoll => {
            inner.session.hello();
            let state = inner.state_store.load().unwrap_or_default();
            Ok(Some(json!({
                "job": inner.session.poll_job(),
                "state": state,
                "config": inner.config_tx.borrow().config,
            })))
        }
        IpcCommand::SessionComplete {
            job_id,
            ok,
            payload,
            error,
        } => {
            if *ok {
                if let Some(state_value) = payload.as_ref().and_then(|value| value.get("state")) {
                    if let Ok(state) = serde_json::from_value(state_value.clone()) {
                        let _state_guard = inner
                            .state_lock
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        let mut current = inner.state_store.load().unwrap_or_default();
                        let incoming: pc_guard_core::state::State = state;
                        current.active_profile = incoming.active_profile;
                        current.closed_pieces = incoming.closed_pieces;
                        current.orca_resume = incoming.orca_resume;
                        current.orca_closed_at = incoming.orca_closed_at;
                        current.parsec_saved_mode = incoming.parsec_saved_mode;
                        current.busy = incoming.busy;
                        current.busy_step = incoming.busy_step;
                        current.last_result = incoming.last_result;
                        if current.active_profile.as_deref() == Some("parsec") {
                            current.active_profile = None;
                        }
                        let _ = inner.state_store.save(&current);
                        sync_profiles_from_store(inner);
                    }
                }
            }
            inner
                .session
                .complete(job_id, *ok, payload.clone(), error.clone());
            Ok(Some(json!({ "accepted": true })))
        }
        IpcCommand::ReportParsec { guests } => {
            inner.session.report_parsec(guests.clone());
            Ok(Some(json!({ "accepted": true })))
        }
        IpcCommand::ReportDiscordMute {
            paused,
            holding,
            apps,
        } => {
            inner
                .session
                .report_discord(*paused, *holding, apps.clone());
            Ok(Some(json!({ "accepted": true })))
        }
        IpcCommand::GetGameWarnings => get_game_warnings(inner).map(Some),
        IpcCommand::EnsureLogin => ensure_login(inner).map(Some),
        IpcCommand::SetDiscordMutePaused { paused } => dispatch_session(
            inner,
            SessionJobKind::SetDiscordMutePaused { paused: *paused },
        )
        .map(Some),
        IpcCommand::RecordDiscordMuteKey => {
            dispatch_session(inner, SessionJobKind::RecordDiscordMuteKey).map(Some)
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
            degraded_sources: guard.degraded_sources.clone(),
        }
    };
    let telemetry = status.telemetry;
    let active_profile = manager.active_profile().filter(|name| name != "parsec");
    let can_revert = manager.last_snapshot().is_some();
    let uptime_secs = inner.clock.now().as_secs();
    let sink = current_alerts(inner);
    let pending_alerts = sink.pending_alerts();
    let mut degraded_sources = status.degraded_sources;
    if let Some(reason) = sink.degraded_reason() {
        degraded_sources.push(format!("alertas: {reason}"));
    }
    Ok(json!({
        "status": status.health.as_str(),
        "health": status.health.as_str(),
        "cpu_temp_c": telemetry.as_ref().and_then(|value| value.cpu_temp_c),
        "gpu_temp_c": telemetry.as_ref().and_then(|value| value.gpu_temp_c),
        "fan_rpms": telemetry.as_ref().map(|value| value.fan_rpms.clone()).unwrap_or_default(),
        "active_profile": active_profile,
        "can_revert": can_revert,
        "session_worker": inner.session.worker_connected(),
        "parsec_guests": inner.session.parsec_guests(),
        "discord_mute": {
            "paused": inner.session.discord_status().0,
            "holding": inner.session.discord_status().1,
            "apps": inner.session.discord_status().2,
        },
        "uptime_secs": uptime_secs,
        "pending_alerts": pending_alerts,
        "degraded_sources": degraded_sources,
    }))
}

fn list_profiles(inner: &DaemonInner) -> Result<Value> {
    let manager = current_profiles(inner);
    let profiles: Vec<String> = manager
        .list_profiles()?
        .into_iter()
        .filter(|name| name != "parsec")
        .collect();
    Ok(json!({ "profiles": profiles }))
}

fn modes_enabled(inner: &DaemonInner) -> bool {
    inner.config_tx.borrow().config.modes.enabled
}

fn dispatch_session(inner: &DaemonInner, kind: SessionJobKind) -> Result<Value> {
    inner
        .session
        .submit_and_wait(kind, Duration::from_secs(600))
}

fn get_game_warnings(inner: &DaemonInner) -> Result<Value> {
    if !modes_enabled(inner) {
        return Ok(json!({ "warnings": [] }));
    }
    dispatch_session(inner, SessionJobKind::QueryGameWarnings)
}

fn ensure_login(inner: &DaemonInner) -> Result<Value> {
    if !modes_enabled(inner) {
        return Ok(json!({ "skipped": true }));
    }
    let job_id = inner.session.submit(SessionJobKind::EnsureLogin)?;
    Ok(json!({ "queued": true, "job_id": job_id }))
}

fn apply_profile(inner: &DaemonInner, name: &str, dry_run: bool, force: bool) -> Result<Value> {
    let runtime = inner.config_tx.borrow().clone();
    if (runtime.config.modes.enabled && matches!(name, "jogo" | "trabalho"))
        || (runtime.config.parsec.enabled && name == "parsec")
    {
        let kind = match name {
            "jogo" => SessionJobKind::EnterGame { force, dry_run },
            "trabalho" => SessionJobKind::EnterWork {
                dry_run,
                relaunch_apps: true,
            },
            _ => SessionJobKind::ApplyParsec { dry_run },
        };
        let payload = dispatch_session(inner, kind)?;
        if !dry_run {
            let _state_guard = inner
                .state_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut state = inner.state_store.load()?;
            if name != "parsec" {
                state.active_profile = Some(name.to_string());
                inner.state_store.save(&state)?;
            }
            sync_profiles_from_store(inner);
        }
        return Ok(json!({
            "profile": name,
            "dry_run": dry_run,
            "actions": payload.get("actions").cloned().unwrap_or(json!([])),
            "result": payload,
        }));
    }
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

async fn parsec_loop(inner: Arc<DaemonInner>) -> Result<()> {
    let mut shutdown_rx = inner.shutdown_tx.subscribe();
    let mut auto_parsec = false;
    let mut empty_since: Option<std::time::Instant> = None;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let runtime = inner.config_tx.borrow().clone();
        if runtime.config.parsec.enabled && inner.session.worker_connected() {
            let guests = inner.session.parsec_guests();
            if !guests.is_empty() {
                empty_since = None;
                if !auto_parsec {
                    auto_parsec = true;
                    let inner_job = Arc::clone(&inner);
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = dispatch_session(
                            &inner_job,
                            SessionJobKind::ApplyParsec { dry_run: false },
                        );
                    })
                    .await;
                }
            } else if auto_parsec {
                let now = std::time::Instant::now();
                match empty_since {
                    None => empty_since = Some(now),
                    Some(since)
                        if now.duration_since(since)
                            >= Duration::from_secs(
                                runtime.config.parsec.disconnect_grace_secs.max(1),
                            ) =>
                    {
                        auto_parsec = false;
                        empty_since = None;
                        let inner_job = Arc::clone(&inner);
                        let _ = tokio::task::spawn_blocking(move || {
                            let _ = dispatch_session(
                                &inner_job,
                                SessionJobKind::RestoreParsec { dry_run: false },
                            );
                        })
                        .await;
                    }
                    Some(_) => {}
                }
            }
        }
        let interval = Duration::from_secs(runtime.config.parsec.poll_interval_secs.max(1));
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            _ = tokio::time::sleep(interval) => {}
        }
    }
    Ok(())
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
    let sink = current_alerts(inner);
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
    let profile_names: Vec<String> = new_config.profiles.keys().cloned().collect();
    {
        let _state_guard = inner
            .state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let new_manager = ProfileManager::from_config(
            &new_config,
            Arc::clone(&inner.power_backend),
            Arc::clone(&inner.display_backend),
            Arc::clone(&inner.process_backend),
        )
        .with_state_store(inner.state_store.clone());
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
        if new_config.thermal != thermal.config {
            thermal.config = new_config.thermal.clone();
            thermal.engine = ThermalEngine::new(new_config.thermal.clone());
        }
    }
    {
        let mut alerts = inner
            .alerts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *alerts = new_alerts;
    }
    let generation = inner.config_tx.borrow().generation.saturating_add(1);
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

fn sync_profiles_from_store(inner: &DaemonInner) {
    let manager = current_profiles(inner);
    if let Err(err) = manager.reload_from_store() {
        tracing::warn!(
            error = %err,
            "falha ao sincronizar ProfileManager com state.json"
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use pc_guard_core::state::State;

    #[test]
    fn cursor_inicial_de_energia_vem_do_state_e_inicializa_reader() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("config.toml");
        let state_store = StateStore::new(state_path_for(&config_path));
        assert_eq!(initial_power_cursor_from_state(&config_path), 0);

        state_store
            .save(&State {
                last_power_record_id: Some(182400),
                ..State::default()
            })
            .expect("salvar state");
        let cursor = initial_power_cursor_from_state(&config_path);
        assert_eq!(cursor, 182400);

        let monitor = WindowsPowerMonitor::new(vec![41, 6008], cursor);
        let state = monitor.state.lock().expect("lock monitor");
        assert_eq!(
            state.reader.last_processed(),
            182400,
            "PowerEventReader deve iniciar com o último EventRecordID persistido"
        );
    }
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
