use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pc_guard_core::protocol::{IpcCommand, IpcRequest};
use pc_guard_core::state::State;
use pc_guard_core::AppConfig;
use pc_guard_modes::session::{SessionJob, SessionJobKind};
use serde_json::json;

use crate::state::{
    parsec_apply_message, parsec_failure_message, parsec_restore_message, switch_failure_message,
};
use crate::transport::{IpcTransport, PipeTransport};

#[derive(Debug, Clone)]
pub struct SessionNotify {
    pub title: String,
    pub body: String,
    pub error: bool,
}

pub struct SessionRuntime {
    pub discord_paused: bool,
    pub discord_holding: bool,
    pub discord_apps: Vec<String>,
    mute_vk: u16,
}

impl Default for SessionRuntime {
    fn default() -> Self {
        Self {
            discord_paused: false,
            discord_holding: false,
            discord_apps: Vec::new(),
            mute_vk: 0x7E,
        }
    }
}

impl SessionRuntime {
    pub fn new() -> Self {
        Self::default()
    }
}

pub fn run_session_worker(pipe_name: String, stop: Arc<AtomicBool>, events: Sender<SessionNotify>) {
    let mut transport = match PipeTransport::new(pipe_name) {
        Ok(transport) => transport,
        Err(err) => {
            eprintln!("pc-guard-tray: worker de sessão sem IPC: {err}");
            return;
        }
    };
    let mut runtime = SessionRuntime::new();
    let mut last_parsec = Instant::now() - Duration::from_secs(10);
    let mut last_mic = Instant::now() - Duration::from_secs(10);
    let mut last_keys_refresh = Instant::now() - Duration::from_secs(60);
    let mut request_id = 1u64;
    let mut primed_parsec = false;
    let started = Instant::now();

    let _ = send(&mut transport, &mut request_id, IpcCommand::SessionHello);

    // Login sweep: só nos primeiros 10 minutos após o boot, espelhando o script original.
    if boot_age_minutes().unwrap_or(99) < 10 {
        let _ = send(&mut transport, &mut request_id, IpcCommand::EnsureLogin);
    }

    while !stop.load(Ordering::SeqCst) {
        let poll = send(&mut transport, &mut request_id, IpcCommand::SessionPoll);
        if let Ok(response) = poll {
            if let Some(payload) = response.payload {
                if let Some(job_value) = payload.get("job") {
                    if !job_value.is_null() {
                        if let Ok(job) = serde_json::from_value::<SessionJob>(job_value.clone()) {
                            let config = payload
                                .get("config")
                                .cloned()
                                .and_then(|value| serde_json::from_value::<AppConfig>(value).ok())
                                .unwrap_or_else(AppConfig::default_starter);
                            let mut state = payload
                                .get("state")
                                .cloned()
                                .and_then(|value| serde_json::from_value::<State>(value).ok())
                                .unwrap_or_default();
                            runtime.mute_vk = vk_of(&config.discord_mute.key);
                            notify_job_start(&events, &job.job);
                            let result = execute_job(&config, &mut state, &job.job, &mut runtime);
                            let (ok, body, error) = match result {
                                Ok(value) => {
                                    notify_job_success(&events, &job.job);
                                    let mut payload = value;
                                    if let Some(map) = payload.as_object_mut() {
                                        map.insert("state".into(), json!(state));
                                    } else {
                                        payload = json!({ "result": payload, "state": state });
                                    }
                                    (true, Some(payload), None)
                                }
                                Err(err) => {
                                    let message = format!("{err:#}");
                                    notify_job_failure(&events, &job.job, &message);
                                    (false, None, Some(message))
                                }
                            };
                            let _ = send(
                                &mut transport,
                                &mut request_id,
                                IpcCommand::SessionComplete {
                                    job_id: job.id,
                                    ok,
                                    payload: body,
                                    error,
                                },
                            );
                        }
                    }
                }

                if let Some(config_value) = payload.get("config") {
                    if let Ok(config) = serde_json::from_value::<AppConfig>(config_value.clone()) {
                        runtime.mute_vk = vk_of(&config.discord_mute.key);
                        if config.parsec.enabled
                            && last_parsec.elapsed()
                                >= Duration::from_secs(config.parsec.poll_interval_secs.max(1))
                        {
                            report_parsec(
                                &mut transport,
                                &mut request_id,
                                &config,
                                &mut primed_parsec,
                            );
                            last_parsec = Instant::now();
                        }
                        if config.discord_mute.enabled
                            && last_mic.elapsed()
                                >= Duration::from_millis(
                                    config.discord_mute.poll_interval_ms.max(50),
                                )
                        {
                            tick_discord(
                                &config,
                                &mut runtime,
                                last_keys_refresh.elapsed() > Duration::from_secs(30),
                            );
                            if last_keys_refresh.elapsed() > Duration::from_secs(30) {
                                last_keys_refresh = Instant::now();
                            }
                            let _ = send(
                                &mut transport,
                                &mut request_id,
                                IpcCommand::ReportDiscordMute {
                                    paused: runtime.discord_paused,
                                    holding: runtime.discord_holding,
                                    apps: runtime.discord_apps.clone(),
                                },
                            );
                            last_mic = Instant::now();
                        }
                    }
                }
            }
        }

        let _ = started;
        thread::sleep(Duration::from_millis(200));
    }

    release_mute(&mut runtime);
}

fn send(
    transport: &mut PipeTransport,
    request_id: &mut u64,
    command: IpcCommand,
) -> Result<pc_guard_core::protocol::IpcResponse, crate::transport::TransportError> {
    let id = format!("session-{}", *request_id);
    *request_id += 1;
    transport.send(IpcRequest::new(id, command))
}

fn emit(events: &Sender<SessionNotify>, body: &str, error: bool) {
    let _ = events.send(SessionNotify {
        title: "pc-guard".to_string(),
        body: body.to_string(),
        error,
    });
}

fn notify_job_start(events: &Sender<SessionNotify>, job: &SessionJobKind) {
    match job {
        SessionJobKind::ApplyParsec { dry_run } if !*dry_run => {
            emit(events, "Aplicando ajuste de monitor do Parsec...", false);
        }
        SessionJobKind::RestoreParsec { dry_run } if !*dry_run => {
            emit(events, "Restaurando resolução após o Parsec...", false);
        }
        SessionJobKind::EnsureLogin => {
            emit(events, "Aplicando modo do login...", false);
        }
        _ => {}
    }
}

fn notify_job_success(events: &Sender<SessionNotify>, job: &SessionJobKind) {
    match job {
        SessionJobKind::ApplyParsec { dry_run } if !*dry_run => {
            emit(events, parsec_apply_message(), false);
        }
        SessionJobKind::RestoreParsec { dry_run } if !*dry_run => {
            emit(events, parsec_restore_message(), false);
        }
        SessionJobKind::EnsureLogin => {
            emit(events, "Modo do login aplicado", false);
        }
        _ => {}
    }
}

fn notify_job_failure(events: &Sender<SessionNotify>, job: &SessionJobKind, error: &str) {
    match job {
        SessionJobKind::ApplyParsec { .. } | SessionJobKind::RestoreParsec { .. } => {
            emit(events, &parsec_failure_message(error), true);
        }
        SessionJobKind::EnsureLogin => {
            emit(events, &switch_failure_message("login", error), true);
        }
        _ => {}
    }
}

fn execute_job(
    config: &AppConfig,
    state: &mut State,
    job: &SessionJobKind,
    runtime: &mut SessionRuntime,
) -> anyhow::Result<serde_json::Value> {
    match job {
        SessionJobKind::SetDiscordMutePaused { paused } => {
            runtime.discord_paused = *paused;
            if *paused {
                release_mute(runtime);
            }
            Ok(json!({ "paused": paused }))
        }
        SessionJobKind::RecordDiscordMuteKey => {
            thread::sleep(Duration::from_secs(5));
            send_key(runtime.mute_vk, true)?;
            thread::sleep(Duration::from_millis(150));
            send_key(runtime.mute_vk, false)?;
            Ok(json!({ "recorded": true }))
        }
        other => execute_mode_job(config, state, other),
    }
}

#[cfg(windows)]
fn execute_mode_job(
    config: &AppConfig,
    state: &mut State,
    job: &SessionJobKind,
) -> anyhow::Result<serde_json::Value> {
    pc_guard_modes::windows::execute_session_job(config, state, job)
}

#[cfg(not(windows))]
fn execute_mode_job(
    _config: &AppConfig,
    _state: &mut State,
    _job: &SessionJobKind,
) -> anyhow::Result<serde_json::Value> {
    anyhow::bail!("trabalhos de sessão disponíveis apenas no Windows")
}

fn report_parsec(
    transport: &mut PipeTransport,
    request_id: &mut u64,
    config: &AppConfig,
    primed: &mut bool,
) {
    let path = config
        .parsec
        .log_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(default_parsec_log_path);
    // Relê log.txt e log.txt.1 a cada ciclo para acompanhar rotação.
    let guests = pc_guard_modes::guests_from_log_files(&path);
    if !*primed {
        *primed = true;
    }
    let _ = send(transport, request_id, IpcCommand::ReportParsec { guests });
}

fn default_parsec_log_path() -> PathBuf {
    #[cfg(windows)]
    {
        pc_guard_modes::windows::default_parsec_log_path()
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("Parsec").join("log.txt")
    }
}

#[cfg(windows)]
fn tick_discord(config: &AppConfig, runtime: &mut SessionRuntime, _refresh: bool) {
    if runtime.discord_paused {
        release_mute(runtime);
        runtime.discord_apps.clear();
        return;
    }
    if let Ok(apps) = pc_guard_modes::windows::mic_apps_in_use(&config.discord_mute) {
        runtime.discord_apps = apps;
        if !runtime.discord_apps.is_empty() {
            if !runtime.discord_holding {
                let _ = send_key(runtime.mute_vk, true);
                runtime.discord_holding = true;
            }
        } else {
            release_mute(runtime);
        }
    }
}

#[cfg(not(windows))]
fn tick_discord(_config: &AppConfig, _runtime: &mut SessionRuntime, _refresh: bool) {}

fn release_mute(runtime: &mut SessionRuntime) {
    if runtime.discord_holding {
        let _ = send_key(runtime.mute_vk, false);
        runtime.discord_holding = false;
    }
}

#[cfg(windows)]
fn send_key(vk: u16, down: bool) -> anyhow::Result<()> {
    pc_guard_modes::windows::send_vk(vk, down)
}

#[cfg(not(windows))]
fn send_key(_vk: u16, _down: bool) -> anyhow::Result<()> {
    Ok(())
}

fn vk_of(name: &str) -> u16 {
    match name.trim().to_ascii_uppercase().as_str() {
        "F13" => 0x7C,
        "F14" => 0x7D,
        "F15" => 0x7E,
        "F16" => 0x7F,
        _ => 0x7E,
    }
}

fn boot_age_minutes() -> Option<u64> {
    #[cfg(windows)]
    {
        let ticks = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
        Some(ticks / 60_000)
    }
    #[cfg(not(windows))]
    {
        None
    }
}
