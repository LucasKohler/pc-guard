use pc_guard_core::protocol::{IpcCommand, IpcRequest};
use serde_json::Value;

use crate::transport::IpcTransport;

pub const MENU_ID_REVERT_PROFILE: &str = "revert-profile";
pub const MENU_ID_RELOAD_CONFIG: &str = "reload-config";
pub const MENU_ID_OPEN_CONFIG: &str = "open-config";
pub const MENU_ID_QUIT_TRAY: &str = "quit-tray";
pub const MENU_ID_DISCORD_PAUSE: &str = "discord-pause";
pub const MENU_ID_DISCORD_RECORD: &str = "discord-record";
pub const PROFILE_MENU_ID_PREFIX: &str = "profile:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Ok,
    Alert,
    Disconnected,
}

impl Health {
    pub fn label(self) -> &'static str {
        match self {
            Health::Ok => "OK",
            Health::Alert => "Alerta",
            Health::Disconnected => "Desconectado",
        }
    }
}

/// Dados de saúde/telemetria extraídos da resposta de `GetStatus`.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusReport {
    pub health: Health,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub active_profile: Option<String>,
    pub can_revert: bool,
    pub discord_paused: bool,
    pub discord_holding: bool,
    pub discord_apps: Vec<String>,
    pub parsec_guests: Vec<String>,
}

impl Default for StatusReport {
    fn default() -> Self {
        Self {
            health: Health::Ok,
            cpu_temp_c: None,
            gpu_temp_c: None,
            active_profile: None,
            can_revert: false,
            discord_paused: false,
            discord_holding: false,
            discord_apps: Vec::new(),
            parsec_guests: Vec::new(),
        }
    }
}

impl StatusReport {
    /// Aceita o payload canônico `{"status": "ok|alerta|...", "cpu_temp_c": ..,
    /// "gpu_temp_c": .., "active_profile": ..}` e variações de chaves comuns
    /// (`health`, `temperatures`, `thermal`).
    ///
    /// Payload ausente, não-objeto ou sem campo de saúde reconhecível é erro:
    /// o chamador não deve tratar a resposta como saudável.
    pub fn from_payload(payload: Option<&Value>) -> Result<Self, String> {
        let Some(value) = payload else {
            return Err("GetStatus retornou sem payload".to_string());
        };
        if !value.is_object() {
            return Err("payload de GetStatus não é um objeto".to_string());
        }
        let Some(health) = health_in(value, 0) else {
            return Err("payload de GetStatus sem campo de saúde reconhecível".to_string());
        };

        let cpu_temp_c = find_temperature(value, &["cpu_temp_c", "cpu_temp", "cpu_c", "cpu"]);
        let gpu_temp_c = find_temperature(value, &["gpu_temp_c", "gpu_temp", "gpu_c", "gpu"]);
        let active_profile = find_active_profile(value);
        let can_revert = value
            .get("can_revert")
            .and_then(Value::as_bool)
            .or_else(|| has_previous_snapshot(value))
            .unwrap_or(active_profile.is_some());
        let discord = value.get("discord_mute");
        let discord_paused = discord
            .and_then(|item| item.get("paused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let discord_holding = discord
            .and_then(|item| item.get("holding"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let discord_apps = discord
            .and_then(|item| item.get("apps"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let parsec_guests = value
            .get("parsec_guests")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            health,
            cpu_temp_c,
            gpu_temp_c,
            active_profile,
            can_revert,
            discord_paused,
            discord_holding,
            discord_apps,
            parsec_guests,
        })
    }
}

fn health_in(value: &Value, depth: u8) -> Option<Health> {
    if depth > 2 {
        return None;
    }
    if let Some(alert) = value.get("alert").and_then(Value::as_bool) {
        return Some(if alert { Health::Alert } else { Health::Ok });
    }
    if let Some(healthy) = value.get("healthy").and_then(Value::as_bool) {
        return Some(if healthy { Health::Ok } else { Health::Alert });
    }
    if let Some(alerts) = value.get("alerts").and_then(Value::as_array) {
        if !alerts.is_empty() {
            return Some(Health::Alert);
        }
    }

    let mut found_ok = false;
    for key in [
        "health",
        "status",
        "state",
        "severity",
        "level",
        "overall",
        "cpu_health",
        "gpu_health",
        "cpu_severity",
        "gpu_severity",
        "thermal_severity",
        "thermal",
        "cpu",
        "gpu",
    ] {
        match value.get(key) {
            Some(Value::String(raw)) => {
                if health_from_str(raw) == Health::Alert {
                    return Some(Health::Alert);
                }
                found_ok = true;
            }
            Some(Value::Bool(flag)) => {
                if !*flag {
                    return Some(Health::Alert);
                }
                found_ok = true;
            }
            Some(nested @ Value::Object(_)) => {
                if let Some(nested_health) = health_in(nested, depth + 1) {
                    if nested_health == Health::Alert {
                        return Some(Health::Alert);
                    }
                    found_ok = true;
                }
            }
            _ => {}
        }
    }
    if found_ok {
        Some(Health::Ok)
    } else {
        None
    }
}

fn health_from_str(raw: &str) -> Health {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ok" | "normal" | "healthy" | "saudavel" | "saudável" | "green" | "verde" | "running" => {
            Health::Ok
        }
        "alert" | "alerta" | "warn" | "warning" | "crit" | "critical" | "degraded" | "error"
        | "erro" | "red" | "vermelho" => Health::Alert,
        _ => Health::Alert,
    }
}

fn find_temperature(value: &Value, keys: &[&str]) -> Option<f32> {
    for key in keys {
        if let Some(temp) = value.get(*key).and_then(Value::as_f64) {
            return Some(temp as f32);
        }
    }
    for container_key in ["temperatures", "thermal", "temps"] {
        if let Some(container) = value.get(container_key) {
            for key in keys {
                if let Some(temp) = container.get(*key).and_then(Value::as_f64) {
                    return Some(temp as f32);
                }
            }
        }
    }
    None
}

fn find_active_profile(value: &Value) -> Option<String> {
    if let Some(name) = profile_in(value) {
        return Some(name);
    }
    value.get("state").and_then(profile_in)
}

fn profile_in(value: &Value) -> Option<String> {
    for key in ["active_profile", "profile"] {
        let Some(raw) = value.get(key).and_then(Value::as_str) else {
            continue;
        };
        if !raw.is_empty() {
            return Some(raw.to_string());
        }
    }
    None
}

fn has_previous_snapshot(value: &Value) -> Option<bool> {
    let previous = |container: &Value| {
        if let Some(previous) = container.get("previous_profile") {
            return Some(!previous.is_null() && previous.as_str() != Some(""));
        }
        container
            .get("previous_snapshot")
            .map(|snapshot| !snapshot.is_null())
    };
    if let Some(found) = previous(value) {
        return Some(found);
    }
    value.get("state").and_then(previous)
}

fn parse_profiles(payload: Option<&Value>) -> Vec<String> {
    let Some(payload) = payload else {
        return Vec::new();
    };
    let items = match payload {
        Value::Array(items) => Some(items.as_slice()),
        Value::Object(map) => map
            .get("profiles")
            .and_then(Value::as_array)
            .map(Vec::as_slice),
        _ => None,
    };
    let Some(items) = items else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(name) => {
                if name.is_empty() {
                    None
                } else {
                    Some(name.clone())
                }
            }
            Value::Object(map) => map
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrayState {
    pub health: Health,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub active_profile: Option<String>,
    pub can_revert: bool,
    pub profiles: Vec<String>,
    pub last_error: Option<String>,
    pub discord_paused: bool,
    pub discord_holding: bool,
    pub discord_apps: Vec<String>,
    pub parsec_guests: Vec<String>,
}

impl TrayState {
    pub fn disconnected() -> Self {
        Self {
            health: Health::Disconnected,
            cpu_temp_c: None,
            gpu_temp_c: None,
            active_profile: None,
            can_revert: false,
            profiles: Vec::new(),
            last_error: None,
            discord_paused: false,
            discord_holding: false,
            discord_apps: Vec::new(),
            parsec_guests: Vec::new(),
        }
    }

    pub fn apply_report(&mut self, report: StatusReport) {
        self.health = report.health;
        self.cpu_temp_c = report.cpu_temp_c;
        self.gpu_temp_c = report.gpu_temp_c;
        self.active_profile = report.active_profile.filter(|name| name != "parsec");
        self.can_revert = report.can_revert;
        self.last_error = None;
        self.discord_paused = report.discord_paused;
        self.discord_holding = report.discord_holding;
        self.discord_apps = report.discord_apps.clone();
        self.parsec_guests = report.parsec_guests;
    }

    pub fn apply_profiles(&mut self, profiles: Vec<String>) {
        self.profiles = profiles
            .into_iter()
            .filter(|name| name != "parsec")
            .collect();
    }

    pub fn mark_disconnected(&mut self, error: Option<String>) {
        self.health = Health::Disconnected;
        self.cpu_temp_c = None;
        self.gpu_temp_c = None;
        self.active_profile = None;
        self.can_revert = false;
        self.last_error = error;
        self.parsec_guests.clear();
    }

    pub fn tooltip(&self) -> String {
        let base = match self.health {
            Health::Disconnected => {
                "pc-guard — Desconectado\nServiço indisponível; reconectando automaticamente"
                    .to_string()
            }
            health => {
                let profile = self.active_profile.as_deref().unwrap_or("nenhum");
                format!(
                    "pc-guard — {}\nCPU: {} | GPU: {}\nPerfil ativo: {}",
                    health.label(),
                    format_temperature(self.cpu_temp_c),
                    format_temperature(self.gpu_temp_c),
                    profile
                )
            }
        };
        let mute = if self.discord_paused {
            "Mudo Discord: pausado".to_string()
        } else if self.discord_holding {
            format!("Mudo Discord: {}", self.discord_apps.join(", "))
        } else {
            "Mudo Discord: livre".to_string()
        };
        format!("{base}\n{mute}\n{}", self.parsec_status())
    }

    pub fn parsec_status(&self) -> String {
        if self.parsec_guests.is_empty() {
            "Parsec: nenhum convidado".to_string()
        } else {
            "Parsec: convidado conectado".to_string()
        }
    }

    pub fn menu(&self) -> MenuModel {
        let connected = self.health != Health::Disconnected;
        let header_lines = vec![
            format!("Status: {}", self.health.label()),
            format!(
                "CPU: {} | GPU: {}",
                format_temperature(self.cpu_temp_c),
                format_temperature(self.gpu_temp_c)
            ),
        ];

        let profiles = self
            .profiles
            .iter()
            .map(|name| ProfileMenuItem {
                id: format!("{PROFILE_MENU_ID_PREFIX}{name}"),
                name: name.clone(),
                checked: self.active_profile.as_deref() == Some(name.as_str()),
                enabled: connected,
            })
            .collect();

        MenuModel {
            header_lines,
            profiles,
            revert: MenuEntry {
                id: MENU_ID_REVERT_PROFILE,
                label: "Reverter perfil anterior",
                enabled: connected && self.can_revert,
            },
            reload: MenuEntry {
                id: MENU_ID_RELOAD_CONFIG,
                label: "Recarregar configuração",
                enabled: connected,
            },
            open_config: MenuEntry {
                id: MENU_ID_OPEN_CONFIG,
                label: "Abrir arquivo de configuração",
                enabled: true,
            },
            quit: MenuEntry {
                id: MENU_ID_QUIT_TRAY,
                label: "Sair da bandeja",
                enabled: true,
            },
            discord_pause: MenuEntry {
                id: MENU_ID_DISCORD_PAUSE,
                label: if self.discord_paused {
                    "Retomar mudo do Discord"
                } else {
                    "Pausar mudo do Discord"
                },
                enabled: connected,
            },
            discord_record: MenuEntry {
                id: MENU_ID_DISCORD_RECORD,
                label: "Gravar tecla F15 no Discord (5s)",
                enabled: connected,
            },
            discord_status: if self.discord_paused {
                "Discord: pausado".to_string()
            } else if self.discord_holding {
                format!("Discord mutado: {}", self.discord_apps.join(", "))
            } else {
                "Discord: nenhuma IA no microfone".to_string()
            },
            parsec_status: self.parsec_status(),
        }
    }

    pub fn view(&self) -> TrayView {
        TrayView {
            health: self.health,
            tooltip: self.tooltip(),
            menu: self.menu(),
        }
    }
}

fn format_temperature(temp: Option<f32>) -> String {
    match temp {
        Some(value) if value.is_finite() => format!("{value:.1}°C"),
        _ => "—".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileMenuItem {
    pub id: String,
    pub name: String,
    pub checked: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuModel {
    pub header_lines: Vec<String>,
    pub profiles: Vec<ProfileMenuItem>,
    pub revert: MenuEntry,
    pub reload: MenuEntry,
    pub open_config: MenuEntry,
    pub quit: MenuEntry,
    pub discord_pause: MenuEntry,
    pub discord_record: MenuEntry,
    pub discord_status: String,
    pub parsec_status: String,
}

pub fn switch_start_message(profile: &str) -> String {
    format!("Aplicando modo {profile}...")
}

pub fn switch_success_message(profile: &str) -> String {
    match profile {
        "jogo" => "Modo jogo ativo".to_string(),
        "trabalho" => "Modo trabalho ativo".to_string(),
        other => format!("Modo {other} ativo"),
    }
}

pub fn switch_failure_message(profile: &str, error: &str) -> String {
    format!("Falha ao aplicar modo {profile}: {error}")
}

pub fn parsec_apply_message() -> &'static str {
    "Parsec: monitor em 1920x1080 60 Hz"
}

pub fn parsec_restore_message() -> &'static str {
    "Parsec: resolução anterior restaurada"
}

pub fn parsec_failure_message(error: &str) -> String {
    format!("Falha no ajuste do monitor Parsec: {error}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayView {
    pub health: Health,
    pub tooltip: String,
    pub menu: MenuModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    SelectProfile(String),
    RevertProfile,
    ReloadConfig,
    OpenConfig,
    ToggleDiscordMute,
    RecordDiscordMuteKey,
    Exit,
}

impl MenuAction {
    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            MENU_ID_REVERT_PROFILE => Some(MenuAction::RevertProfile),
            MENU_ID_RELOAD_CONFIG => Some(MenuAction::ReloadConfig),
            MENU_ID_OPEN_CONFIG => Some(MenuAction::OpenConfig),
            MENU_ID_QUIT_TRAY => Some(MenuAction::Exit),
            MENU_ID_DISCORD_PAUSE => Some(MenuAction::ToggleDiscordMute),
            MENU_ID_DISCORD_RECORD => Some(MenuAction::RecordDiscordMuteKey),
            _ => id
                .strip_prefix(PROFILE_MENU_ID_PREFIX)
                .filter(|name| !name.is_empty())
                .map(|name| MenuAction::SelectProfile(name.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollOutcome {
    Refreshed,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActionOutcome {
    CommandSent(IpcCommand),
    CommandRejected(String),
    Offline,
    OpenConfig,
    Exit,
}

#[derive(Debug)]
pub struct TrayController {
    state: TrayState,
    next_request_id: u64,
}

impl Default for TrayController {
    fn default() -> Self {
        Self::new()
    }
}

impl TrayController {
    pub fn new() -> Self {
        Self {
            state: TrayState::disconnected(),
            next_request_id: 1,
        }
    }

    pub fn state(&self) -> &TrayState {
        &self.state
    }

    pub fn view(&self) -> TrayView {
        self.state.view()
    }

    fn next_request(&mut self, command: IpcCommand) -> IpcRequest {
        let id = format!("tray-{}", self.next_request_id);
        self.next_request_id += 1;
        IpcRequest::new(id, command)
    }

    /// Consulta o serviço. Falhas de transporte/IPC levam a tray a
    /// `Desconectado` e não propagam erro: a próxima chamada tenta reconectar.
    pub fn poll(&mut self, transport: &mut dyn IpcTransport) -> PollOutcome {
        let status_request = self.next_request(IpcCommand::GetStatus);
        let status_response = match transport.send(status_request) {
            Ok(response) => response,
            Err(err) => {
                self.state.mark_disconnected(Some(err.to_string()));
                return PollOutcome::Disconnected;
            }
        };
        if !status_response.ok {
            let message = status_response
                .error
                .unwrap_or_else(|| "GetStatus retornou erro".to_string());
            self.state.mark_disconnected(Some(message));
            return PollOutcome::Disconnected;
        }
        let report = match StatusReport::from_payload(status_response.payload.as_ref()) {
            Ok(report) => report,
            Err(message) => {
                self.state.mark_disconnected(Some(message));
                return PollOutcome::Disconnected;
            }
        };

        let profiles_request = self.next_request(IpcCommand::ListProfiles);
        let profiles_response = match transport.send(profiles_request) {
            Ok(response) => response,
            Err(err) => {
                self.state.mark_disconnected(Some(err.to_string()));
                return PollOutcome::Disconnected;
            }
        };
        if !profiles_response.ok {
            let message = profiles_response
                .error
                .unwrap_or_else(|| "ListProfiles retornou erro".to_string());
            self.state.mark_disconnected(Some(message));
            return PollOutcome::Disconnected;
        }
        let profiles = parse_profiles(profiles_response.payload.as_ref());

        self.state.apply_report(report);
        self.state.apply_profiles(profiles);
        PollOutcome::Refreshed
    }

    /// Simula o clique em um item do menu pelo seu id.
    pub fn click(
        &mut self,
        transport: &mut dyn IpcTransport,
        menu_id: &str,
    ) -> Option<ActionOutcome> {
        let action = MenuAction::from_menu_id(menu_id)?;
        Some(self.handle_action(transport, action))
    }

    pub fn handle_action(
        &mut self,
        transport: &mut dyn IpcTransport,
        action: MenuAction,
    ) -> ActionOutcome {
        let command = match &action {
            MenuAction::SelectProfile(name) => IpcCommand::ApplyProfile {
                name: name.clone(),
                dry_run: false,
                force: false,
            },
            MenuAction::RevertProfile => IpcCommand::RevertProfile,
            MenuAction::ReloadConfig => IpcCommand::ReloadConfig,
            MenuAction::OpenConfig => return ActionOutcome::OpenConfig,
            MenuAction::ToggleDiscordMute => IpcCommand::SetDiscordMutePaused {
                paused: !self.state.discord_paused,
            },
            MenuAction::RecordDiscordMuteKey => IpcCommand::RecordDiscordMuteKey,
            MenuAction::Exit => return ActionOutcome::Exit,
        };

        let request = self.next_request(command.clone());
        match transport.send(request) {
            Ok(response) if response.ok => {
                match &command {
                    IpcCommand::ApplyProfile { name, dry_run, .. } if !*dry_run => {
                        self.state.active_profile = Some(name.clone());
                        self.state.can_revert = true;
                    }
                    IpcCommand::RevertProfile => {
                        self.state.active_profile = None;
                        self.state.can_revert = false;
                    }
                    _ => {}
                }
                ActionOutcome::CommandSent(command)
            }
            Ok(response) => {
                let message = response
                    .error
                    .unwrap_or_else(|| "comando rejeitado pelo serviço".to_string());
                ActionOutcome::CommandRejected(message)
            }
            Err(err) => {
                self.state.mark_disconnected(Some(err.to_string()));
                ActionOutcome::Offline
            }
        }
    }
}
