use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use pc_guard_core::modes::{DiscordMuteConfig, ModesConfig, PieceConfig};
use pc_guard_core::state::OrcaResumeAgent;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_TYPE, DEVMODEW, DM_DISPLAYFREQUENCY,
    DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_QWORD,
    REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_F15,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

use crate::display::{refresh_compatible, DisplaySample};
use crate::engine::{ModeHost, OpenBotNotify};
use crate::matcher::ProcessSnapshot;
use crate::mic::{match_mic_apps, MicKeyState};
use crate::parsec::ParsecLogCursor;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn run_command(program: &str, args: &[&str]) -> Result<std::process::Output> {
    Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("falha ao executar {program}"))
}

fn command_exists(program: &str) -> bool {
    Command::new("where")
        .arg(program)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

pub struct WindowsModeHost;

impl WindowsModeHost {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsModeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeHost for WindowsModeHost {
    fn snapshot_processes(&mut self) -> Result<Vec<ProcessSnapshot>> {
        snapshot_processes()
    }

    fn close_main_windows(&mut self, pids: &[u32]) -> Result<()> {
        close_main_windows(pids);
        Ok(())
    }

    fn kill_processes(&mut self, pids: &[u32]) -> Result<()> {
        for pid in pids {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .output();
        }
        Ok(())
    }

    fn process_alive(&mut self, pid: u32) -> bool {
        snapshot_processes()
            .map(|processes| processes.iter().any(|process| process.pid == pid))
            .unwrap_or(false)
    }

    fn launch_piece(&mut self, piece: &PieceConfig) -> Result<()> {
        if let Some(aumid) = piece.aumid.as_deref().filter(|value| !value.is_empty()) {
            Command::new("explorer.exe")
                .arg(format!(r"shell:AppsFolder\{aumid}"))
                .spawn()
                .with_context(|| format!("falha ao abrir AUMID {aumid}"))?;
            return Ok(());
        }
        if let Some(exe) = piece.exe.as_deref().filter(|value| !value.is_empty()) {
            if Path::new(exe).exists() {
                Command::new(exe)
                    .spawn()
                    .with_context(|| format!("falha ao abrir {exe}"))?;
                return Ok(());
            }
        }
        bail!("{}: sem aumid/exe para abrir", piece.display_name());
    }

    fn docker_cli_available(&mut self) -> bool {
        command_exists("docker")
    }

    fn docker_running(&mut self) -> bool {
        run_command("docker", &["desktop", "status"])
            .map(|output| {
                String::from_utf8_lossy(&output.stdout).lines().any(|line| {
                    line.trim() == "Status running"
                        || line.contains("Status") && line.contains("running")
                })
            })
            .unwrap_or(false)
    }

    fn hindsight_healthy(&mut self, health_url: &str) -> bool {
        ureq_health(health_url)
    }

    fn docker_compose_stop(&mut self, compose: &str) -> Result<()> {
        let _ = run_command(
            "docker",
            &["compose", "-f", compose, "stop", "--timeout", "30"],
        )?;
        Ok(())
    }

    fn docker_compose_up(&mut self, compose: &str) -> Result<()> {
        let _ = run_command("docker", &["compose", "-f", compose, "up", "-d"])?;
        Ok(())
    }

    fn docker_desktop_stop(&mut self) -> Result<()> {
        let _ = run_command("docker", &["desktop", "stop", "--timeout", "120"])?;
        Ok(())
    }

    fn docker_desktop_start(&mut self) -> Result<()> {
        let _ = run_command("docker", &["desktop", "start", "--timeout", "240"])?;
        Ok(())
    }

    fn docker_info_ok(&mut self) -> bool {
        run_command("docker", &["info"])
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    fn leftover_docker_pids(&mut self) -> Result<Vec<u32>> {
        let names = [
            "Docker Desktop",
            "com.docker.backend",
            "com.docker.build",
            "com.docker.service",
        ];
        Ok(snapshot_processes()?
            .into_iter()
            .filter(|process| {
                let stem = process.name.strip_suffix(".exe").unwrap_or(&process.name);
                names.iter().any(|name| stem.eq_ignore_ascii_case(name))
                    || process
                        .path
                        .as_deref()
                        .is_some_and(|path| path.to_ascii_lowercase().contains(r"\docker\docker\"))
            })
            .map(|process| process.pid)
            .collect())
    }

    fn wsl_shutdown(&mut self) -> Result<()> {
        let _ = run_command("wsl.exe", &["--shutdown"])?;
        Ok(())
    }

    fn vmmem_running(&mut self) -> bool {
        snapshot_processes()
            .map(|processes| {
                processes.iter().any(|process| {
                    let stem = process.name.strip_suffix(".exe").unwrap_or(&process.name);
                    stem.eq_ignore_ascii_case("vmmem") || stem.eq_ignore_ascii_case("vmmemWSL")
                })
            })
            .unwrap_or(false)
    }

    fn stop_scheduled_task(&mut self, task: &str) -> Result<()> {
        let _ = run_command("schtasks", &["/End", "/TN", task])?;
        Ok(())
    }

    fn start_scheduled_task(&mut self, task: &str) -> Result<()> {
        let output = run_command("schtasks", &["/Run", "/TN", task])?;
        if !output.status.success() {
            bail!(
                "schtasks /Run falhou para '{task}': {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(())
    }

    fn scheduled_task_enabled(&mut self, task: &str) -> Result<Option<bool>> {
        let output = run_command("schtasks", &["/Query", "/TN", task, "/FO", "LIST", "/V"])?;
        if !output.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if text.contains("disabled") || text.contains("desabilitad") {
            Ok(Some(false))
        } else {
            Ok(Some(true))
        }
    }

    fn set_scheduled_task_enabled(&mut self, task: &str, enabled: bool) -> Result<()> {
        let flag = if enabled { "/ENABLE" } else { "/DISABLE" };
        let output = run_command("schtasks", &["/Change", "/TN", task, flag])?;
        if !output.status.success() {
            bail!(
                "schtasks /Change falhou para '{task}': {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(())
    }

    fn windows_game_mode(&mut self) -> Result<bool> {
        Ok(
            read_hkcu_dword(r"Software\Microsoft\GameBar", "AutoGameModeEnabled")?.unwrap_or(1)
                != 0,
        )
    }

    fn set_windows_game_mode(&mut self, enabled: bool) -> Result<()> {
        write_hkcu_dword(
            r"Software\Microsoft\GameBar",
            "AutoGameModeEnabled",
            u32::from(enabled),
        )
    }

    fn orca_available(&mut self) -> bool {
        command_exists("orca")
    }

    fn orca_agents_in_states(&mut self, states: &[&str]) -> Result<Vec<OrcaResumeAgent>> {
        let mut agents = Vec::new();
        for state in states {
            let output = run_command("orca", &["agent", "list", "--state", state, "--json"])?;
            if !output.status.success() {
                continue;
            }
            let value: serde_json::Value =
                serde_json::from_slice(&output.stdout).unwrap_or_default();
            if let Some(list) = value
                .pointer("/result/agents")
                .and_then(|item| item.as_array())
            {
                for agent in list {
                    if let Some(id) = agent.get("orcaSessionId").and_then(|item| item.as_str()) {
                        agents.push(OrcaResumeAgent {
                            id: id.to_string(),
                            agent: agent
                                .get("agent")
                                .and_then(|item| item.as_str())
                                .unwrap_or("")
                                .to_string(),
                            workspace: agent
                                .get("workspace")
                                .and_then(|item| item.as_str())
                                .unwrap_or("")
                                .to_string(),
                            title: agent
                                .get("title")
                                .and_then(|item| item.as_str())
                                .unwrap_or("")
                                .to_string(),
                        });
                    }
                }
            }
        }
        Ok(agents)
    }

    fn orca_runtime_reachable(&mut self) -> bool {
        run_command("orca", &["status", "--json"])
            .ok()
            .and_then(|output| serde_json::from_slice::<serde_json::Value>(&output.stdout).ok())
            .and_then(|value| {
                value
                    .pointer("/result/runtime/reachable")
                    .and_then(|item| item.as_bool())
            })
            .unwrap_or(false)
    }

    fn orca_send(&mut self, session_id: &str, message: &str) -> Result<bool> {
        let target = format!("orca_session_id:{session_id}");
        let output = run_command("orca", &["agent", "send", &target, message, "--json"])?;
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        Ok(value
            .get("ok")
            .and_then(|item| item.as_bool())
            .unwrap_or(false))
    }

    fn orca_run_automation(&mut self, id: &str) -> Result<bool> {
        let output = run_command("orca", &["automations", "run", id, "--json"])?;
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        Ok(value
            .get("ok")
            .and_then(|item| item.as_bool())
            .unwrap_or(false))
    }

    fn process_orca_running(&mut self) -> bool {
        snapshot_processes()
            .map(|processes| {
                processes.iter().any(|process| {
                    process
                        .name
                        .strip_suffix(".exe")
                        .unwrap_or(&process.name)
                        .eq_ignore_ascii_case("Orca")
                })
            })
            .unwrap_or(false)
    }

    fn opencode_run_workers(&mut self) -> Result<usize> {
        Ok(snapshot_processes()?
            .into_iter()
            .filter(|process| {
                process.command_line.as_deref().is_some_and(|line| {
                    let lower = line.to_ascii_lowercase();
                    (lower.contains("opencode") || lower.contains("opencode-cli"))
                        && lower.contains(" run")
                })
            })
            .count())
    }

    fn notify_openbot(&mut self, cli: &str, agent: &str, task: &str) -> Result<OpenBotNotify> {
        let mut child = Command::new("node")
            .args([cli, "run", agent, task, "--json"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("falha ao iniciar openbot-cli")?;
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                let mut stdout = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut stdout);
                }
                let code = status.code().unwrap_or(-1);
                if code == 0 {
                    let delivery_id = stdout
                        .split("\"deliveryId\"")
                        .nth(1)
                        .and_then(|rest| rest.split('"').nth(1))
                        .map(str::to_string);
                    return Ok(OpenBotNotify::Delivered { delivery_id });
                }
                if code == 5 {
                    return Ok(OpenBotNotify::Unreachable);
                }
                let detail = stdout.lines().next().unwrap_or("sem saída").to_string();
                return Ok(OpenBotNotify::Failed { code, detail });
            }
            if started.elapsed() >= Duration::from_secs(20) {
                let _ = child.kill();
                return Ok(OpenBotNotify::Timeout);
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn node_available(&mut self) -> bool {
        command_exists("node")
    }

    fn path_exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn sleep(&mut self, duration: Duration) {
        thread::sleep(duration);
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn log(&mut self, message: &str) {
        eprintln!("pc-guard: {message}");
        pc_guard_core::append_log_line(&pc_guard_core::default_log_path(), message);
    }
}

fn ureq_health(url: &str) -> bool {
    // Sem dependência HTTP extra: PowerShell Invoke-RestMethod curto.
    let script = format!(
        "try {{ (Invoke-RestMethod -Uri '{}' -TimeoutSec 5).status }} catch {{ '' }}",
        url.replace('\'', "''")
    );
    Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "healthy")
        .unwrap_or(false)
}

pub fn snapshot_processes() -> Result<Vec<ProcessSnapshot>> {
    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine | ConvertTo-Json -Compress",
        ])
        .output()
        .context("falha ao listar processos")?;
    if !output.status.success() {
        bail!(
            "Get-CimInstance Win32_Process falhou: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
    let items = match value {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(_) => vec![value],
        _ => Vec::new(),
    };
    Ok(items
        .into_iter()
        .filter_map(|item| {
            Some(ProcessSnapshot {
                pid: item.get("ProcessId")?.as_u64()? as u32,
                parent_pid: item
                    .get("ParentProcessId")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32,
                name: item
                    .get("Name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                path: item
                    .get("ExecutablePath")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                command_line: item
                    .get("CommandLine")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            })
        })
        .collect())
}

struct CloseWindowsState {
    pids: Vec<u32>,
}

unsafe extern "system" fn enum_close(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &*(lparam.0 as *const CloseWindowsState);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if state.pids.contains(&pid) && IsWindowVisible(hwnd).as_bool() {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    BOOL(1)
}

fn close_main_windows(pids: &[u32]) {
    let state = CloseWindowsState {
        pids: pids.to_vec(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_close), LPARAM(&state as *const _ as isize));
    }
}

pub fn current_display(device: &str) -> Result<DisplaySample> {
    let device_wide = wide(device);
    let mut devmode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplaySettingsW(
            PCWSTR(device_wide.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut devmode,
        )
        .as_bool()
    };
    if !ok {
        bail!("EnumDisplaySettings falhou para {device}");
    }
    Ok(DisplaySample {
        device: device.to_string(),
        width: devmode.dmPelsWidth,
        height: devmode.dmPelsHeight,
        refresh_hz: devmode.dmDisplayFrequency,
    })
}

pub fn display_supports(device: &str, width: u32, height: u32, refresh_hz: u32) -> bool {
    let device_wide = wide(device);
    let mut index = 0u32;
    loop {
        let mut devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsW(
                PCWSTR(device_wide.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(index),
                &mut devmode,
            )
            .as_bool()
        };
        if !ok {
            break;
        }
        index += 1;
        if devmode.dmPelsWidth == width
            && devmode.dmPelsHeight == height
            && refresh_compatible(refresh_hz, devmode.dmDisplayFrequency)
        {
            return true;
        }
    }
    false
}

fn resolved_refresh_hz(device: &str, width: u32, height: u32, requested: u32) -> u32 {
    if display_supports_exact(device, width, height, requested) {
        return requested;
    }
    if requested == 60 && display_supports_exact(device, width, height, 59) {
        return 59;
    }
    if requested == 59 && display_supports_exact(device, width, height, 60) {
        return 60;
    }
    requested
}

fn display_supports_exact(device: &str, width: u32, height: u32, refresh_hz: u32) -> bool {
    let device_wide = wide(device);
    let mut index = 0u32;
    loop {
        let mut devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsW(
                PCWSTR(device_wide.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(index),
                &mut devmode,
            )
            .as_bool()
        };
        if !ok {
            break;
        }
        index += 1;
        if devmode.dmPelsWidth == width
            && devmode.dmPelsHeight == height
            && devmode.dmDisplayFrequency == refresh_hz
        {
            return true;
        }
    }
    false
}

pub fn apply_display(sample: &DisplaySample, persist: bool, test_only: bool) -> Result<()> {
    if !display_supports(
        &sample.device,
        sample.width,
        sample.height,
        sample.refresh_hz,
    ) {
        bail!(
            "O monitor não aceita {}x{} @ {} Hz.",
            sample.width,
            sample.height,
            sample.refresh_hz
        );
    }
    let refresh_hz = resolved_refresh_hz(
        &sample.device,
        sample.width,
        sample.height,
        sample.refresh_hz,
    );
    let device_wide = wide(&sample.device);
    let mut current = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        let _ = EnumDisplaySettingsW(
            PCWSTR(device_wide.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut current,
        );
    }
    current.dmPelsWidth = sample.width;
    current.dmPelsHeight = sample.height;
    current.dmDisplayFrequency = refresh_hz;
    current.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let flags = if test_only {
        CDS_TYPE(2)
    } else if persist {
        CDS_TYPE(1)
    } else {
        CDS_TYPE(0)
    };
    let result = unsafe {
        ChangeDisplaySettingsExW(
            PCWSTR(device_wide.as_ptr()),
            Some(&current),
            HWND::default(),
            flags,
            None,
        )
    };
    if result.0 != 0 {
        bail!(
            "O Windows recusou {}x{} @ {} Hz (código {}).",
            sample.width,
            sample.height,
            sample.refresh_hz,
            result.0
        );
    }
    Ok(())
}

pub fn default_parsec_log_path() -> PathBuf {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\lucas\AppData\Roaming"));
    appdata.join("Parsec").join("log.txt")
}

pub fn read_parsec_log(
    path: &Path,
    cursor: &mut ParsecLogCursor,
) -> Result<Vec<crate::parsec::ParsecLogEvent>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut file = File::open(path).with_context(|| format!("abrir {}", path.display()))?;
    let len = file.metadata()?.len();
    if len < cursor.offset {
        cursor.offset = 0;
    }
    file.seek(SeekFrom::Start(cursor.offset))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    Ok(cursor.ingest(len, &text))
}

pub fn send_vk(vk: u16, down: bool) -> Result<()> {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: if down {
                    Default::default()
                } else {
                    KEYEVENTF_KEYUP
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    if sent != 1 {
        bail!("SendInput recusou a tecla {vk}");
    }
    Ok(())
}

pub fn vk_from_key_name(name: &str) -> u16 {
    match name.trim().to_ascii_uppercase().as_str() {
        "F13" => 0x7C,
        "F14" => 0x7D,
        "F15" => VK_F15.0,
        "F16" => 0x7F,
        "F17" => 0x80,
        "F18" => 0x81,
        "F19" => 0x82,
        "F20" => 0x83,
        "F21" => 0x84,
        "F22" => 0x85,
        "F23" => 0x86,
        "F24" => 0x87,
        other => other
            .strip_prefix('F')
            .and_then(|n| n.parse::<u16>().ok())
            .map(|n| 0x6F + n)
            .unwrap_or(VK_F15.0),
    }
}

pub fn boot_filetime() -> u64 {
    // Aproxima o boot a partir de GetTickCount64; suficiente para descartar usos anteriores.
    let ticks_ms = unsafe { GetTickCount64() };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let unix_100ns = now.as_secs() * 10_000_000 + u64::from(now.subsec_nanos()) / 100;
    let epoch_diff = 116_444_736_000_000_000u64;
    unix_100ns + epoch_diff - ticks_ms * 10_000
}

pub fn mic_apps_in_use(config: &DiscordMuteConfig) -> Result<Vec<String>> {
    let keys = list_mic_keys()?;
    let matches = match_mic_apps(&config.apps, &keys);
    let boot = boot_filetime();
    let processes = snapshot_processes()?;
    let paths: Vec<String> = processes
        .iter()
        .filter_map(|process| process.path.clone())
        .collect();
    let mut states = Vec::new();
    for matched in &matches {
        states.push(read_mic_state(&matched.key_name, matched.packaged)?);
    }
    Ok(crate::mic::evaluate_mic_usage(
        &matches, &states, boot, &paths,
    ))
}

fn list_mic_keys() -> Result<Vec<(String, bool)>> {
    let root = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let mut keys = Vec::new();
    for name in enum_subkeys(root)? {
        if name.eq_ignore_ascii_case("NonPackaged") {
            continue;
        }
        keys.push((name, true));
    }
    let nonpackaged = format!(r"{root}\NonPackaged");
    for name in enum_subkeys(&nonpackaged).unwrap_or_default() {
        keys.push((name, false));
    }
    Ok(keys)
}

fn read_mic_state(key_name: &str, packaged: bool) -> Result<MicKeyState> {
    let root = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let path = if packaged {
        format!(r"{root}\{key_name}")
    } else {
        format!(r"{root}\NonPackaged\{key_name}")
    };
    Ok(MicKeyState {
        key_name: key_name.to_string(),
        packaged,
        last_start: read_hkcu_qword(&path, "LastUsedTimeStart")?,
        last_stop: read_hkcu_qword(&path, "LastUsedTimeStop")?,
    })
}

fn enum_subkeys(path: &str) -> Result<Vec<String>> {
    unsafe {
        let mut hkey = HKEY::default();
        let wide_path = wide(path);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide_path.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let status = RegEnumKeyExW(
                hkey,
                index,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            );
            if status.is_err() {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
            index += 1;
        }
        let _ = RegCloseKey(hkey);
        Ok(names)
    }
}

fn read_hkcu_dword(path: &str, name: &str) -> Result<Option<u32>> {
    read_hkcu_value(path, name).map(|value| {
        value.and_then(|bytes| {
            if bytes.len() >= 4 {
                Some(u32::from_le_bytes(bytes[..4].try_into().ok()?))
            } else {
                None
            }
        })
    })
}

fn read_hkcu_qword(path: &str, name: &str) -> Result<Option<u64>> {
    read_hkcu_value(path, name).map(|value| {
        value.and_then(|bytes| {
            if bytes.len() >= 8 {
                Some(u64::from_le_bytes(bytes[..8].try_into().ok()?))
            } else {
                None
            }
        })
    })
}

fn read_hkcu_value(path: &str, name: &str) -> Result<Option<Vec<u8>>> {
    unsafe {
        let mut hkey = HKEY::default();
        let wide_path = wide(path);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide_path.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return Ok(None);
        }
        let wide_name = wide(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let query = RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        );
        if query.is_err() || size == 0 {
            let _ = RegCloseKey(hkey);
            return Ok(None);
        }
        let mut buf = vec![0u8; size as usize];
        let query = RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if query.is_err() {
            return Ok(None);
        }
        let _ = (REG_DWORD, REG_QWORD);
        Ok(Some(buf))
    }
}

fn write_hkcu_dword(path: &str, name: &str, value: u32) -> Result<()> {
    unsafe {
        let mut hkey = HKEY::default();
        let wide_path = wide(path);
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide_path.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .context("criar chave GameBar")?;
        let wide_name = wide(name);
        let bytes = value.to_le_bytes();
        RegSetValueExW(hkey, PCWSTR(wide_name.as_ptr()), 0, REG_DWORD, Some(&bytes))
            .ok()
            .context("gravar AutoGameModeEnabled")?;
        let _ = RegCloseKey(hkey);
        Ok(())
    }
}

pub fn execute_session_job(
    config: &pc_guard_core::AppConfig,
    state: &mut pc_guard_core::state::State,
    job: &crate::session::SessionJobKind,
) -> Result<serde_json::Value> {
    match job {
        crate::session::SessionJobKind::QueryGameWarnings => {
            let mut host = WindowsModeHost::new();
            let mut engine =
                crate::engine::ModeEngine::new(&config.modes, &mut host, std::process::id());
            let warnings = engine.game_warnings()?;
            Ok(serde_json::json!({ "warnings": warnings }))
        }
        crate::session::SessionJobKind::EnterGame { force, dry_run } => {
            let mut host = WindowsModeHost::new();
            let mut engine =
                crate::engine::ModeEngine::new(&config.modes, &mut host, std::process::id());
            let outcome = engine.enter_game(state, *force, *dry_run)?;
            if !outcome.warnings.is_empty() && !*force {
                bail!("{}", outcome.message);
            }
            Ok(serde_json::to_value(outcome)?)
        }
        crate::session::SessionJobKind::EnterWork {
            dry_run,
            relaunch_apps,
        } => {
            let mut host = WindowsModeHost::new();
            let mut engine =
                crate::engine::ModeEngine::new(&config.modes, &mut host, std::process::id());
            let outcome = engine.enter_work(state, *dry_run, *relaunch_apps)?;
            Ok(serde_json::to_value(outcome)?)
        }
        crate::session::SessionJobKind::EnsureLogin => {
            let mut host = WindowsModeHost::new();
            let mut engine =
                crate::engine::ModeEngine::new(&config.modes, &mut host, std::process::id());
            let outcome = engine.ensure_login(state, false)?;
            Ok(serde_json::to_value(outcome)?)
        }
        crate::session::SessionJobKind::ApplyParsec { dry_run } => {
            apply_parsec_mode(config, state, *dry_run)
        }
        crate::session::SessionJobKind::RestoreParsec { dry_run } => {
            restore_parsec_mode(config, state, *dry_run)
        }
        crate::session::SessionJobKind::SetDiscordMutePaused { .. }
        | crate::session::SessionJobKind::RecordDiscordMuteKey => {
            Ok(serde_json::json!({ "accepted": true }))
        }
    }
}

fn apply_parsec_mode(
    config: &pc_guard_core::AppConfig,
    state: &mut pc_guard_core::state::State,
    dry_run: bool,
) -> Result<serde_json::Value> {
    let current = current_display(&config.parsec.monitor)?;
    if crate::display::is_parsec_resolution(&current, &config.parsec.mode) {
        return Ok(serde_json::json!({
            "message": format!("Já está no modo Parsec: {}x{} @ {} Hz", current.width, current.height, current.refresh_hz)
        }));
    }
    if !dry_run {
        state.parsec_saved_mode = Some(pc_guard_core::state::SavedDisplayMode {
            device: current.device.clone(),
            width: current.width,
            height: current.height,
            refresh_hz: current.refresh_hz,
        });
    }
    let target = DisplaySample {
        device: config.parsec.monitor.clone(),
        width: config.parsec.mode.width,
        height: config.parsec.mode.height,
        refresh_hz: config.parsec.mode.refresh_hz,
    };
    apply_display(&target, false, dry_run)?;
    Ok(serde_json::json!({
        "message": format!("Modo Parsec: {}x{} @ {} Hz", target.width, target.height, target.refresh_hz)
    }))
}

fn restore_parsec_mode(
    config: &pc_guard_core::AppConfig,
    state: &mut pc_guard_core::state::State,
    dry_run: bool,
) -> Result<serde_json::Value> {
    let current = current_display(&config.parsec.monitor)?;
    if !crate::display::is_parsec_resolution(&current, &config.parsec.mode) {
        return Ok(serde_json::json!({
            "message": format!("Já está no modo normal: {}x{} @ {} Hz", current.width, current.height, current.refresh_hz)
        }));
    }
    let saved = state.parsec_saved_mode.as_ref().map(|mode| DisplaySample {
        device: mode.device.clone(),
        width: mode.width,
        height: mode.height,
        refresh_hz: mode.refresh_hz,
    });
    let target = crate::display::restore_mode(
        saved.as_ref(),
        &config.parsec.mode,
        &config.parsec.fallback,
        &config.parsec.monitor,
    );
    apply_display(&target, false, dry_run)?;
    Ok(serde_json::json!({
        "message": format!("Modo normal: {}x{} @ {} Hz", target.width, target.height, target.refresh_hz)
    }))
}

#[allow(dead_code)]
fn _keep_modes_import(_: &ModesConfig) {}
