use std::collections::BTreeSet;
use std::mem::size_of;
use std::process::Command;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use pc_guard_core::config::{AppLaunch, ProfileConfig};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_UPDATEREGISTRY,
    DEVMODEW, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW,
    DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_MODE,
};

use crate::backend::{DisplayBackend, PowerBackend, ProcessBackend};
use crate::manager::ProfileManager;
use crate::types::DisplayMode;

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_string(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

fn is_guid(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

#[derive(Debug, Default, Clone)]
pub struct WindowsPowerBackend;

impl WindowsPowerBackend {
    pub fn new() -> Self {
        Self
    }

    fn run_powercfg(args: &[&str]) -> Result<String> {
        let output = Command::new("powercfg")
            .args(args)
            .output()
            .with_context(|| format!("falha ao executar powercfg {}", args.join(" ")))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            bail!(
                "powercfg {} falhou ({}): {} {}",
                args.join(" "),
                output.status,
                stdout.trim(),
                stderr.trim()
            );
        }
        Ok(format!("{stdout}\n{stderr}"))
    }

    fn parse_plans(output: &str) -> Vec<(String, String)> {
        let mut plans = Vec::new();
        for line in output.lines() {
            let Some(guid) = line.split_whitespace().find(|token| is_guid(token)) else {
                continue;
            };
            let name = match (line.find('('), line.rfind(')')) {
                (Some(start), Some(end)) if end > start + 1 => {
                    line[start + 1..end].trim().to_string()
                }
                _ => String::new(),
            };
            plans.push((guid.to_string(), name));
        }
        plans
    }

    fn resolve_plan(plan: &str) -> Result<String> {
        let requested = plan.trim();
        if requested.is_empty() {
            bail!("nome do plano de energia não pode ser vazio");
        }
        if is_guid(requested) {
            return Ok(requested.to_string());
        }
        let listed = Self::run_powercfg(&["/list"])?;
        let plans = Self::parse_plans(&listed);
        let requested_lower = requested.to_lowercase();
        if let Some((guid, _)) = plans
            .iter()
            .find(|(_, name)| name.trim().to_lowercase() == requested_lower)
        {
            return Ok(guid.clone());
        }
        if let Some(group) = plan_alias_group(requested) {
            if let Some((guid, _)) = plans
                .iter()
                .find(|(_, name)| plan_alias_group(name).is_some_and(|candidate| candidate == group))
            {
                return Ok(guid.clone());
            }
        }
        let available = plans
            .iter()
            .map(|(_, name)| name.as_str())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        bail!("plano de energia '{plan}' não encontrado (disponíveis: {available})");
    }

    fn active_plan_guid(output: &str) -> Result<String> {
        let plans = Self::parse_plans(output);
        let Some((guid, _)) = plans.into_iter().next() else {
            bail!(
                "não foi possível interpretar o plano de energia ativo: {}",
                output.trim()
            );
        };
        Ok(guid)
    }
}

fn plan_alias_group(name: &str) -> Option<&'static str> {
    let normalized = name.trim().to_lowercase();
    match normalized.as_str() {
        "equilibrado" | "balanced" | "scheme_balanced" => Some("balanced"),
        "alto desempenho"
        | "high performance"
        | "high_performance"
        | "scheme_min" => Some("high-performance"),
        "economia de energia" | "power saver" | "power_saver" | "scheme_max" => {
            Some("power-saver")
        }
        _ => None,
    }
}

impl PowerBackend for WindowsPowerBackend {
    fn current_plan(&self) -> Result<Option<String>> {
        let output = Self::run_powercfg(&["/getactivescheme"])?;
        Ok(Some(Self::active_plan_guid(&output)?))
    }

    fn set_plan(&self, plan: &str) -> Result<()> {
        let guid = Self::resolve_plan(plan)?;
        Self::run_powercfg(&["/setactive", &guid])?;
        Ok(())
    }

    fn validate_plan(&self, plan: &str) -> Result<()> {
        Self::resolve_plan(plan).map(|_| ())
    }
}

#[derive(Debug, Default, Clone)]
pub struct WindowsDisplayBackend;

impl WindowsDisplayBackend {
    pub fn new() -> Self {
        Self
    }

    fn active_devices() -> Result<Vec<String>> {
        let mut devices = Vec::new();
        let mut index = 0u32;
        loop {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let ok = unsafe {
                EnumDisplayDevicesW(None, index, &mut device, 0).as_bool()
            };
            if !ok {
                break;
            }
            index += 1;

            let active = (device.StateFlags & DISPLAY_DEVICE_ACTIVE) != 0;
            let mirror = (device.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER) != 0;
            if active && !mirror {
                let name = wide_string(&device.DeviceName);
                if !name.is_empty() {
                    devices.push(name);
                }
            }
        }
        Ok(devices)
    }

    fn mode_from_devmode(device: &str, devmode: &DEVMODEW) -> Option<DisplayMode> {
        if devmode.dmPelsWidth == 0 || devmode.dmPelsHeight == 0 || devmode.dmDisplayFrequency == 0
        {
            return None;
        }
        Some(DisplayMode {
            device: device.to_string(),
            width: devmode.dmPelsWidth,
            height: devmode.dmPelsHeight,
            refresh_hz: devmode.dmDisplayFrequency,
        })
    }

    fn current_mode_of(device: &str) -> Result<Option<DisplayMode>> {
        let device_wide = wide_null(device);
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
            return Ok(None);
        }
        Ok(Self::mode_from_devmode(device, &devmode))
    }

    fn collect_current_modes<F>(devices: &[String], mut fetch: F) -> Result<Vec<DisplayMode>>
    where
        F: FnMut(&str) -> Result<Option<DisplayMode>>,
    {
        let mut modes = Vec::with_capacity(devices.len());
        for device in devices {
            match fetch(device).with_context(|| {
                format!("falha ao consultar modo atual do display ativo '{device}'")
            })? {
                Some(mode) => modes.push(mode),
                None => bail!("display ativo '{device}' não retornou modo atual"),
            }
        }
        Ok(modes)
    }
}

impl DisplayBackend for WindowsDisplayBackend {
    fn list_modes(&self, device: &str) -> Result<Vec<DisplayMode>> {
        let device_wide = wide_null(device);
        let mut unique = BTreeSet::new();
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
            if let Some(mode) = Self::mode_from_devmode(device, &devmode) {
                unique.insert((mode.width, mode.height, mode.refresh_hz));
            }
        }
        Ok(unique
            .into_iter()
            .map(|(width, height, refresh_hz)| DisplayMode {
                device: device.to_string(),
                width,
                height,
                refresh_hz,
            })
            .collect())
    }

    fn current_modes(&self) -> Result<Vec<DisplayMode>> {
        let devices = Self::active_devices()?;
        if devices.is_empty() {
            return match Self::current_mode_of("\\\\.\\DISPLAY1")? {
                Some(mode) => Ok(vec![mode]),
                None => bail!("nenhum display ativo retornou modo atual"),
            };
        }
        Self::collect_current_modes(&devices, Self::current_mode_of)
    }

    fn apply_mode(&self, mode: &DisplayMode) -> Result<()> {
        let available = self.list_modes(&mode.device)?;
        if !available.iter().any(|candidate| {
            candidate.width == mode.width
                && candidate.height == mode.height
                && candidate.refresh_hz == mode.refresh_hz
        }) {
            return Err(crate::error::ProfilesError::UnsupportedDisplayMode {
                device: mode.device.clone(),
                width: mode.width,
                height: mode.height,
                refresh_hz: mode.refresh_hz,
            }
            .into());
        }

        let device_wide = wide_null(&mode.device);
        let devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY,
            dmPelsWidth: mode.width,
            dmPelsHeight: mode.height,
            dmDisplayFrequency: mode.refresh_hz,
            ..Default::default()
        };
        let result = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(device_wide.as_ptr()),
                Some(&devmode),
                HWND::default(),
                CDS_UPDATEREGISTRY,
                None,
            )
        };
        if result != DISP_CHANGE_SUCCESSFUL {
            bail!(
                "ChangeDisplaySettingsExW falhou para {} {}x{}@{}Hz: {result:?}",
                mode.device,
                mode.width,
                mode.height,
                mode.refresh_hz
            );
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct WindowsProcessBackend;

impl WindowsProcessBackend {
    pub fn new() -> Self {
        Self
    }
}

impl ProcessBackend for WindowsProcessBackend {
    fn close_app(&self, app: &str) -> Result<()> {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            bail!("nome de app para fechar não pode ser vazio");
        }
        let image = if trimmed.to_lowercase().ends_with(".exe") {
            trimmed.to_string()
        } else {
            format!("{trimmed}.exe")
        };
        let output = Command::new("taskkill")
            .args(["/IM", &image, "/T", "/F"])
            .output()
            .with_context(|| format!("falha ao executar taskkill para '{image}'"))?;
        if output.status.success() || output.status.code() == Some(128) {
            return Ok(());
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = format!("{stdout} {stderr}").to_lowercase();
        let not_running = combined.contains("not found")
            || combined.contains("não encontrado")
            || combined.contains("não existe")
            || combined.contains("no running instance");
        if not_running {
            return Ok(());
        }
        bail!(
            "taskkill para '{image}' falhou ({}): {}",
            output.status,
            combined.trim()
        );
    }

    fn launch_app(&self, app: &AppLaunch) -> Result<()> {
        if app.executable.trim().is_empty() {
            bail!("executável do app '{}' não pode ser vazio", app.name);
        }
        Command::new(&app.executable)
            .args(&app.args)
            .spawn()
            .with_context(|| {
                format!(
                    "falha ao iniciar app '{}' ({})",
                    app.name, app.executable
                )
            })?;
        Ok(())
    }
}

impl ProfileManager {
    pub fn system(profiles: std::collections::BTreeMap<String, ProfileConfig>) -> Self {
        Self::new(
            profiles,
            Arc::new(WindowsPowerBackend::new()),
            Arc::new(WindowsDisplayBackend::new()),
            Arc::new(WindowsProcessBackend::new()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_modes_rejects_failing_or_missing_active_display() {
        let devices = vec![r"\\.\DISPLAY1".to_string()];

        let err = WindowsDisplayBackend::collect_current_modes(&devices, |_| Ok(None))
            .expect_err("display ativo sem modo atual deve falhar");
        assert!(err.to_string().contains("não retornou modo atual"));

        let err = WindowsDisplayBackend::collect_current_modes(&devices, |_| {
            Err(anyhow::anyhow!("falha simulada"))
        })
        .expect_err("erro ao consultar display ativo deve propagar");
        assert!(format!("{err:#}").contains("falha simulada"));

        let modes = WindowsDisplayBackend::collect_current_modes(&devices, |device| {
            Ok(Some(DisplayMode {
                device: device.to_string(),
                width: 1920,
                height: 1080,
                refresh_hz: 60,
            }))
        })
        .unwrap();
        assert_eq!(modes.len(), 1);
    }

    #[test]
    fn active_plan_guid_returns_guid_instead_of_plan_name() {
        let output = "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Equilibrado)\n";
        assert_eq!(
            WindowsPowerBackend::active_plan_guid(output).unwrap(),
            "381b4222-f694-41f0-9685-ff5bb260df2e"
        );
    }

    #[test]
    fn plan_alias_group_accepts_underscore_aliases() {
        assert_eq!(plan_alias_group("high_performance"), Some("high-performance"));
        assert_eq!(plan_alias_group("power_saver"), Some("power-saver"));
        assert_eq!(plan_alias_group("High_Performance"), Some("high-performance"));
    }
}
