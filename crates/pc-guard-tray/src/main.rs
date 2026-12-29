use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pc_guard_core::AppConfig;
use pc_guard_tray::menu::NativeTrayMenu;
use pc_guard_tray::state::{Health, MenuAction, TrayController, TrayView};
use pc_guard_tray::transport::{IpcTransport, PipeTransport};
use pc_guard_tray::worker::run_session_worker;
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const MAIN_LOOP_TICK_MS: u32 = 100;

enum WorkerRequest {
    Action(MenuAction),
    Stop,
}

enum WorkerEvent {
    View(Box<TrayView>),
}

fn main() {
    let pipe_name = std::env::var("PC_GUARD_PIPE")
        .unwrap_or_else(|_| pc_guard_ipc::DEFAULT_PIPE_NAME.to_string());
    let config_path = config_file_path();

    let initial_view = TrayController::new().view();
    let mut native_menu = NativeTrayMenu::new(&initial_view.menu);
    let tray_icon = match create_tray_icon(&initial_view, &native_menu) {
        Ok(icon) => icon,
        Err(err) => {
            eprintln!("pc-guard-tray: falha ao criar o ícone de bandeja: {err}");
            return;
        }
    };
    let mut rendered_view = initial_view.clone();
    let mut rendered_health = initial_view.health;
    let mut force_menu_sync = false;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop_flag);
    let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();
    let (request_tx, request_rx) = mpsc::channel::<WorkerRequest>();
    let session_pipe = pipe_name.clone();
    let session_stop = Arc::clone(&stop_flag);
    let session_worker = thread::spawn(move || run_session_worker(session_pipe, session_stop));
    let worker = thread::spawn(move || run_worker(request_rx, event_tx, pipe_name, worker_stop));

    let menu_channel = MenuEvent::receiver();
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, MAIN_LOOP_TICK_MS, None);
    }

    let mut running = true;
    let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
    unsafe {
        while windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut message, None, 0, 0)
            .as_bool()
        {
            let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&message);
            windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&message);

            while let Ok(event) = event_rx.try_recv() {
                let WorkerEvent::View(view) = event;
                if *view != rendered_view || force_menu_sync {
                    render_view(&tray_icon, &mut native_menu, &view, &mut rendered_health);
                    rendered_view = *view;
                    force_menu_sync = false;
                }
            }

            while let Ok(menu_event) = menu_channel.try_recv() {
                let Some(action) = MenuAction::from_menu_id(&menu_event.id.0) else {
                    continue;
                };
                match action {
                    MenuAction::OpenConfig => open_config_file(&config_path),
                    MenuAction::Exit => {
                        stop_flag.store(true, Ordering::SeqCst);
                        let _ = request_tx.send(WorkerRequest::Stop);
                        running = false;
                        windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                    }
                    MenuAction::ToggleDiscordMute | MenuAction::RecordDiscordMuteKey => {
                        let _ = request_tx.send(WorkerRequest::Action(action));
                    }
                    other => {
                        if matches!(other, MenuAction::SelectProfile(_)) {
                            // O CheckMenuItem nativo alterna no clique; força sync no
                            // próximo estado mesmo que o poll devolva a mesma TrayView.
                            force_menu_sync = true;
                        }
                        let _ = request_tx.send(WorkerRequest::Action(other));
                    }
                }
            }

            if !running {
                break;
            }
        }
    }

    stop_flag.store(true, Ordering::SeqCst);
    let _ = request_tx.send(WorkerRequest::Stop);
    // Remove o ícone da bandeja antes de sair. Não bloqueia em worker.join():
    // uma chamada IPC em voo pode estar esperando o timeout de 2s.
    drop(tray_icon);
    drop(worker);
    drop(session_worker);
}

fn run_worker(
    requests: Receiver<WorkerRequest>,
    events: Sender<WorkerEvent>,
    pipe_name: String,
    stop_flag: Arc<AtomicBool>,
) {
    if stop_flag.load(Ordering::SeqCst) {
        return;
    }

    let mut controller = TrayController::new();
    let mut transport = match PipeTransport::new(pipe_name) {
        Ok(transport) => transport,
        Err(err) => {
            eprintln!("pc-guard-tray: falha ao iniciar transporte IPC: {err}");
            return;
        }
    };

    if stop_flag.load(Ordering::SeqCst) {
        return;
    }
    poll_and_publish(&mut controller, &mut transport, &events, &stop_flag);
    let mut last_poll = Instant::now();

    while !stop_flag.load(Ordering::SeqCst) {
        let timeout = POLL_INTERVAL.saturating_sub(last_poll.elapsed());
        match requests.recv_timeout(timeout) {
            Ok(WorkerRequest::Stop) => break,
            Ok(WorkerRequest::Action(action)) => {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let sends_ipc = matches!(
                    action,
                    MenuAction::SelectProfile(_)
                        | MenuAction::RevertProfile
                        | MenuAction::ReloadConfig
                        | MenuAction::ToggleDiscordMute
                        | MenuAction::RecordDiscordMuteKey
                );
                if sends_ipc {
                    let action =
                        confirm_game_mode_if_needed(&mut controller, &mut transport, action);
                    let Some(action) = action else {
                        continue;
                    };
                    let _ = controller.handle_action(&mut transport, action);
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    publish(&events, &controller);
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    // Refresca logo após o comando para a bandeja refletir o estado real.
                    poll_and_publish(&mut controller, &mut transport, &events, &stop_flag);
                    last_poll = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        if last_poll.elapsed() >= POLL_INTERVAL {
            poll_and_publish(&mut controller, &mut transport, &events, &stop_flag);
            last_poll = Instant::now();
        }
    }
}

fn confirm_game_mode_if_needed(
    controller: &mut TrayController,
    transport: &mut PipeTransport,
    action: MenuAction,
) -> Option<MenuAction> {
    let MenuAction::SelectProfile(name) = &action else {
        return Some(action);
    };
    if name != "jogo" {
        return Some(action);
    }
    let request = pc_guard_core::protocol::IpcRequest::new(
        "tray-warnings",
        pc_guard_core::protocol::IpcCommand::GetGameWarnings,
    );
    let warnings = match transport.send(request) {
        Ok(response) if response.ok => response
            .payload
            .and_then(|payload| payload.get("warnings").cloned())
            .and_then(|value| serde_json::from_value::<Vec<String>>(value).ok())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if warnings.is_empty() {
        return Some(action);
    }
    if !ask_force_game_mode(&warnings) {
        return None;
    }
    let apply = pc_guard_core::protocol::IpcRequest::new(
        "tray-force-jogo",
        pc_guard_core::protocol::IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: false,
            force: true,
        },
    );
    let _ = transport.send(apply);
    let _ = controller.poll(transport);
    None
}

#[cfg(windows)]
fn ask_force_game_mode(warnings: &[String]) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO};
    let text = format!(
        "Atenção:\n- {}\n\nEntrar no modo jogo mesmo assim? Esse trabalho será interrompido.",
        warnings.join("\n- ")
    );
    let wide_text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_title: Vec<u16> = "Modo jogo"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(wide_text.as_ptr()),
            PCWSTR(wide_title.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        ) == IDYES
    }
}

#[cfg(not(windows))]
fn ask_force_game_mode(_warnings: &[String]) -> bool {
    false
}

fn poll_and_publish(
    controller: &mut TrayController,
    transport: &mut PipeTransport,
    events: &Sender<WorkerEvent>,
    stop_flag: &AtomicBool,
) {
    if stop_flag.load(Ordering::SeqCst) {
        return;
    }
    let _ = controller.poll(transport);
    if stop_flag.load(Ordering::SeqCst) {
        return;
    }
    publish(events, controller);
}

fn publish(events: &Sender<WorkerEvent>, controller: &TrayController) {
    let _ = events.send(WorkerEvent::View(Box::new(controller.view())));
}

fn render_view(
    tray_icon: &TrayIcon,
    native_menu: &mut NativeTrayMenu,
    view: &TrayView,
    rendered_health: &mut Health,
) {
    if let Err(err) = tray_icon.set_tooltip(Some(view.tooltip.as_str())) {
        eprintln!("pc-guard-tray: falha ao atualizar tooltip: {err}");
    }
    native_menu.sync(&view.menu);
    if view.health != *rendered_health {
        match tray_icon.set_icon(Some(health_icon(view.health))) {
            Ok(()) => *rendered_health = view.health,
            Err(err) => eprintln!("pc-guard-tray: falha ao atualizar ícone: {err}"),
        }
    }
}

fn create_tray_icon(
    view: &TrayView,
    native_menu: &NativeTrayMenu,
) -> Result<TrayIcon, tray_icon::Error> {
    TrayIconBuilder::new()
        .with_menu(Box::new(native_menu.menu().clone()))
        .with_tooltip(view.tooltip.as_str())
        .with_icon(health_icon(view.health))
        .build()
}

/// Ícone gerado em memória (círculo colorido): verde=OK, âmbar=Alerta, cinza=Desconectado.
fn health_icon(health: Health) -> Icon {
    let size = 16u32;
    let (red, green, blue) = match health {
        Health::Ok => (46, 160, 67),
        Health::Alert => (219, 154, 4),
        Health::Disconnected => (128, 128, 128),
    };
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 / 2.0 - 1.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            if dx * dx + dy * dy <= radius * radius {
                let offset = ((y * size + x) * 4) as usize;
                rgba[offset] = red;
                rgba[offset + 1] = green;
                rgba[offset + 2] = blue;
                rgba[offset + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("buffer RGBA do ícone é válido")
}

fn config_file_path() -> PathBuf {
    if let Ok(path) = std::env::var("PC_GUARD_CONFIG") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    let program_data = std::env::var("PROGRAMDATA")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| r"C:\ProgramData".to_string());
    PathBuf::from(program_data)
        .join("pc-guard")
        .join("config.toml")
}

fn open_config_file(path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }

    // `create_new` evita sobrescrever um config.toml criado por outro processo.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => match AppConfig::default_starter().to_toml_string() {
            Ok(default_toml) => {
                if let Err(err) = file.write_all(default_toml.as_bytes()) {
                    eprintln!("pc-guard-tray: falha ao escrever config padrão: {err}");
                }
            }
            Err(err) => eprintln!("pc-guard-tray: falha ao gerar config padrão: {err}"),
        },
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => eprintln!("pc-guard-tray: falha ao criar arquivo de configuração: {err}"),
    }

    if let Err(err) = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn()
    {
        eprintln!("pc-guard-tray: falha ao abrir arquivo de configuração: {err}");
    }
}
