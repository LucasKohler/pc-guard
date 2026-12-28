use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use pc_guard_core::AppConfig;
use pc_guard_tray::menu::build_native_menu;
use pc_guard_tray::state::{Health, MenuAction, TrayController, TrayView};
use pc_guard_tray::transport::PipeTransport;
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
    let tray_icon = match create_tray_icon(&initial_view) {
        Ok(icon) => icon,
        Err(err) => {
            eprintln!("pc-guard-tray: falha ao criar o ícone de bandeja: {err}");
            return;
        }
    };
    let mut rendered_view = initial_view.clone();
    let mut rendered_health = initial_view.health;

    let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();
    let (request_tx, request_rx) = mpsc::channel::<WorkerRequest>();
    let worker = thread::spawn(move || run_worker(request_rx, event_tx, pipe_name));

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
                if *view != rendered_view {
                    render_view(&tray_icon, &view, &mut rendered_health);
                    rendered_view = *view;
                }
            }

            while let Ok(menu_event) = menu_channel.try_recv() {
                let Some(action) = MenuAction::from_menu_id(&menu_event.id.0) else {
                    continue;
                };
                match action {
                    MenuAction::OpenConfig => open_config_file(&config_path),
                    MenuAction::Exit => {
                        running = false;
                        windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                    }
                    other => {
                        let _ = request_tx.send(WorkerRequest::Action(other));
                    }
                }
            }

            if !running {
                break;
            }
        }
    }

    let _ = request_tx.send(WorkerRequest::Stop);
    let _ = worker.join();
    drop(tray_icon);
}

fn run_worker(
    requests: Receiver<WorkerRequest>,
    events: Sender<WorkerEvent>,
    pipe_name: String,
) {
    let mut controller = TrayController::new();
    let mut transport = match PipeTransport::new(pipe_name) {
        Ok(transport) => transport,
        Err(err) => {
            eprintln!("pc-guard-tray: falha ao iniciar transporte IPC: {err}");
            return;
        }
    };

    poll_and_publish(&mut controller, &mut transport, &events);
    let mut last_poll = Instant::now();

    loop {
        let timeout = POLL_INTERVAL.saturating_sub(last_poll.elapsed());
        match requests.recv_timeout(timeout) {
            Ok(WorkerRequest::Stop) => break,
            Ok(WorkerRequest::Action(action)) => {
                let sends_ipc = matches!(
                    action,
                    MenuAction::SelectProfile(_)
                        | MenuAction::RevertProfile
                        | MenuAction::ReloadConfig
                );
                if sends_ipc {
                    let _ = controller.handle_action(&mut transport, action);
                    publish(&events, &controller);
                    // Refresca logo após o comando para a bandeja refletir o estado real.
                    poll_and_publish(&mut controller, &mut transport, &events);
                    last_poll = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if last_poll.elapsed() >= POLL_INTERVAL {
            poll_and_publish(&mut controller, &mut transport, &events);
            last_poll = Instant::now();
        }
    }
}

fn poll_and_publish(
    controller: &mut TrayController,
    transport: &mut PipeTransport,
    events: &Sender<WorkerEvent>,
) {
    let _ = controller.poll(transport);
    publish(events, controller);
}

fn publish(events: &Sender<WorkerEvent>, controller: &TrayController) {
    let _ = events.send(WorkerEvent::View(Box::new(controller.view())));
}

fn render_view(tray_icon: &TrayIcon, view: &TrayView, rendered_health: &mut Health) {
    if let Err(err) = tray_icon.set_tooltip(Some(view.tooltip.as_str())) {
        eprintln!("pc-guard-tray: falha ao atualizar tooltip: {err}");
    }
    let menu = build_native_menu(&view.menu);
    tray_icon.set_menu(Some(Box::new(menu)));
    if view.health != *rendered_health {
        match tray_icon.set_icon(Some(health_icon(view.health))) {
            Ok(()) => *rendered_health = view.health,
            Err(err) => eprintln!("pc-guard-tray: falha ao atualizar ícone: {err}"),
        }
    }
}

fn create_tray_icon(view: &TrayView) -> Result<TrayIcon, tray_icon::Error> {
    let menu = build_native_menu(&view.menu);
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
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
    if let Some(project) = directories::ProjectDirs::from("", "", "pc-guard") {
        return project.config_dir().join("config.toml");
    }
    PathBuf::from("config.toml")
}

fn open_config_file(path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if !path.exists() {
        if let Ok(default_toml) = AppConfig::default_starter().to_toml_string() {
            let _ = std::fs::write(path, default_toml);
        }
    }
    if let Err(err) = std::process::Command::new("notepad").arg(path).spawn() {
        eprintln!("pc-guard-tray: falha ao abrir arquivo de configuração: {err}");
    }
}
