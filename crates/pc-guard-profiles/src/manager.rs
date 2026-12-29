use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use pc_guard_core::config::{AppConfig, DisplayTarget, ProfileConfig};
use pc_guard_core::ports::{ProfileApplyReport, ProfileBackend};
use pc_guard_core::state::{ProfileSnapshot, State, StateStore};

use crate::backend::{DisplayBackend, PowerBackend, ProcessBackend};
use crate::error::ProfilesError;
use crate::types::{DisplayMode, SnapshotDetails, NO_ACTIVE_PROFILE};

pub struct ProfileManager {
    profiles: BTreeMap<String, ProfileConfig>,
    power: Arc<dyn PowerBackend>,
    display: Arc<dyn DisplayBackend>,
    processes: Arc<dyn ProcessBackend>,
    store: Option<StateStore>,
    state: Mutex<State>,
    operation_lock: Mutex<()>,
}

impl ProfileManager {
    pub fn new(
        profiles: BTreeMap<String, ProfileConfig>,
        power: Arc<dyn PowerBackend>,
        display: Arc<dyn DisplayBackend>,
        processes: Arc<dyn ProcessBackend>,
    ) -> Self {
        Self {
            profiles,
            power,
            display,
            processes,
            store: None,
            state: Mutex::new(State::default()),
            operation_lock: Mutex::new(()),
        }
    }

    pub fn from_config(
        config: &AppConfig,
        power: Arc<dyn PowerBackend>,
        display: Arc<dyn DisplayBackend>,
        processes: Arc<dyn ProcessBackend>,
    ) -> Self {
        Self::new(config.profiles.clone(), power, display, processes)
    }

    pub fn with_state_store(mut self, store: StateStore) -> Self {
        if let Ok(state) = store.load() {
            self.state = Mutex::new(state);
        }
        self.store = Some(store);
        self
    }

    pub fn last_snapshot(&self) -> Option<ProfileSnapshot> {
        self.lock_state().previous_snapshot.clone()
    }

    pub fn active_profile(&self) -> Option<String> {
        self.lock_state().active_profile.clone()
    }

    /// Recarrega o estado em memória a partir do `state.json`.
    ///
    /// O worker da sessão grava o perfil ativo no disco; sem esta recarga o
    /// `GetStatus` continua devolvendo a cópia lida na criação do manager.
    pub fn reload_from_store(&self) -> Result<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let state = store.load().map_err(anyhow::Error::from)?;
        *self.lock_state() = state;
        Ok(())
    }

    pub fn apply_profile(&self, name: &str, dry_run: bool) -> Result<ProfileApplyReport> {
        let profile = self
            .profiles
            .get(name)
            .ok_or_else(|| ProfilesError::ProfileNotFound(name.to_string()))?
            .clone();
        self.apply_with_name(&profile, name, dry_run)
    }

    fn apply_with_name(
        &self,
        profile: &ProfileConfig,
        name: &str,
        dry_run: bool,
    ) -> Result<ProfileApplyReport> {
        let _operation = self.lock_operation();

        // Valida o perfil inteiro antes de qualquer efeito colateral.
        self.validate_profile(profile)?;
        let planned_modes = self.validate_display_targets(&profile.displays)?;

        let active_before = self.active_profile();
        let snapshot_label = active_before.as_deref().unwrap_or(NO_ACTIVE_PROFILE);
        let snapshot = self.capture_snapshot(snapshot_label)?;

        let mut actions = Vec::new();
        if let Some(plan) = &profile.power_plan {
            actions.push(format!("definir plano de energia: {plan}"));
        }
        for mode in &planned_modes {
            actions.push(format!(
                "aplicar modo de display: {} {}x{}@{}Hz",
                mode.device, mode.width, mode.height, mode.refresh_hz
            ));
        }
        for app in &profile.close_apps {
            actions.push(format!("fechar app: {app}"));
        }
        for app in &profile.launch_apps {
            actions.push(format!("iniciar app: {} ({})", app.name, app.executable));
        }

        if dry_run {
            let actions = actions
                .into_iter()
                .map(|action| format!("dry-run: {action}"))
                .collect();
            return Ok(ProfileApplyReport {
                dry_run: true,
                actions,
            });
        }

        let details = Self::decode_snapshot(&snapshot)?;
        let mut power_started = false;
        let mut displays_started = false;
        let mut actions_done = Vec::new();

        let apply_result: Result<()> = (|| {
            if let Some(plan) = &profile.power_plan {
                power_started = true;
                self.power
                    .set_plan(plan)
                    .with_context(|| format!("falha ao definir plano de energia '{plan}'"))?;
                actions_done.push(format!("definir plano de energia: {plan}"));
            }

            for mode in &planned_modes {
                displays_started = true;
                self.display.apply_mode(mode).with_context(|| {
                    format!(
                        "falha ao aplicar modo de display {} {}x{}@{}Hz",
                        mode.device, mode.width, mode.height, mode.refresh_hz
                    )
                })?;
                actions_done.push(format!(
                    "aplicar modo de display: {} {}x{}@{}Hz",
                    mode.device, mode.width, mode.height, mode.refresh_hz
                ));
            }

            for app in &profile.close_apps {
                self.processes
                    .close_app(app)
                    .with_context(|| format!("falha ao fechar app '{app}'"))?;
                actions_done.push(format!("fechar app: {app}"));
            }

            for app in &profile.launch_apps {
                self.processes.launch_app(app).with_context(|| {
                    format!("falha ao iniciar app '{}' ({})", app.name, app.executable)
                })?;
                actions_done.push(format!("iniciar app: {} ({})", app.name, app.executable));
            }

            Ok(())
        })();

        if let Err(apply_err) = apply_result {
            return match self.restore_previous(&details, power_started, displays_started) {
                Ok(()) => Err(apply_err),
                Err(rollback_err) => Err(ProfilesError::RollbackFailed {
                    apply: format!("{apply_err:#}"),
                    rollback: format!("{rollback_err:#}"),
                }
                .into()),
            };
        }

        let save_result: Result<State> = (|| {
            let current = match &self.store {
                Some(store) => store.load().map_err(anyhow::Error::from)?,
                None => self.lock_state().clone(),
            };
            let mut updated = current;
            updated.active_profile = Some(name.to_string());
            updated.previous_snapshot = Some(snapshot);
            if let Some(store) = &self.store {
                store.save(&updated).map_err(anyhow::Error::from)?;
            }
            Ok(updated)
        })();

        let updated_state = match save_result {
            Ok(updated) => updated,
            Err(save_err) => {
                return match self.restore_previous(&details, power_started, displays_started) {
                    Ok(()) => Err(save_err),
                    Err(rollback_err) => Err(ProfilesError::RollbackFailed {
                        apply: format!("{save_err:#}"),
                        rollback: format!("{rollback_err:#}"),
                    }
                    .into()),
                };
            }
        };
        *self.lock_state() = updated_state;

        Ok(ProfileApplyReport {
            dry_run: false,
            actions: actions_done,
        })
    }

    pub fn snapshot_now(&self) -> Result<Option<ProfileSnapshot>> {
        let _operation = self.lock_operation();
        let active = self.active_profile();
        let label = active.as_deref().unwrap_or(NO_ACTIVE_PROFILE);
        Ok(Some(self.capture_snapshot(label)?))
    }

    pub fn revert_last(&self) -> Result<()> {
        let _operation = self.lock_operation();
        let memory_state = self.lock_state().clone();
        let Some(snapshot) = memory_state.previous_snapshot.clone() else {
            return Err(ProfilesError::NoSnapshot.into());
        };
        let details = Self::decode_snapshot(&snapshot)?;
        let restored_active = if snapshot.profile.is_empty() {
            None
        } else {
            Some(snapshot.profile)
        };

        self.restore_previous(&details, true, true)?;

        let current = match &self.store {
            Some(store) => match store.load() {
                Ok(state) => state,
                Err(err) => {
                    let mut fallback = memory_state;
                    fallback.active_profile = restored_active;
                    fallback.previous_snapshot = None;
                    *self.lock_state() = fallback;
                    return Err(err.into());
                }
            },
            None => memory_state,
        };
        let mut updated = current;
        updated.active_profile = restored_active;
        updated.previous_snapshot = None;
        if let Some(store) = &self.store {
            if let Err(err) = store.save(&updated) {
                *self.lock_state() = updated;
                return Err(err.into());
            }
        }
        *self.lock_state() = updated;
        Ok(())
    }

    fn capture_snapshot(&self, profile_label: &str) -> Result<ProfileSnapshot> {
        let power_plan = self
            .power
            .current_plan()
            .context("falha ao consultar plano de energia atual")?;
        let displays = self
            .display
            .current_modes()
            .context("falha ao consultar modos de display atuais")?;
        let details = SnapshotDetails {
            power_plan,
            displays,
        };
        let details = serde_json::to_value(&details).context("falha ao serializar snapshot")?;
        Ok(ProfileSnapshot {
            profile: profile_label.to_string(),
            captured_at: Utc::now(),
            details,
        })
    }

    fn validate_profile(&self, profile: &ProfileConfig) -> Result<()> {
        if let Some(plan) = &profile.power_plan {
            if let Err(err) = self.power.validate_plan(plan) {
                return Err(ProfilesError::InvalidPowerPlan {
                    plan: plan.clone(),
                    reason: format!("{err:#}"),
                }
                .into());
            }
        }
        for app in &profile.launch_apps {
            if app.executable.contains('/') || app.executable.contains('\\') {
                if !Path::new(&app.executable).is_file() {
                    return Err(ProfilesError::MissingExecutable {
                        name: app.name.clone(),
                        path: app.executable.clone(),
                    }
                    .into());
                }
            }
        }
        Ok(())
    }

    fn validate_display_targets(&self, targets: &[DisplayTarget]) -> Result<Vec<DisplayMode>> {
        let mut modes = Vec::with_capacity(targets.len());
        for target in targets {
            let available = self.display.list_modes(&target.device).with_context(|| {
                format!("falha ao consultar modos suportados de '{}'", target.device)
            })?;
            let mode = DisplayMode {
                device: target.device.clone(),
                width: target.width,
                height: target.height,
                refresh_hz: target.refresh_hz,
            };
            let supported = available.iter().any(|candidate| {
                candidate.device.eq_ignore_ascii_case(&mode.device)
                    && candidate.width == mode.width
                    && candidate.height == mode.height
                    && candidate.refresh_hz == mode.refresh_hz
            });
            if !supported {
                return Err(ProfilesError::UnsupportedDisplayMode {
                    device: mode.device,
                    width: mode.width,
                    height: mode.height,
                    refresh_hz: mode.refresh_hz,
                }
                .into());
            }
            modes.push(mode);
        }
        Ok(modes)
    }

    fn restore_previous(
        &self,
        details: &SnapshotDetails,
        restore_power: bool,
        restore_displays: bool,
    ) -> Result<()> {
        let mut errors = Vec::new();

        if restore_power {
            if let Some(plan) = &details.power_plan {
                if let Err(err) = self.power.set_plan(plan) {
                    errors.push(format!("restaurar plano de energia '{plan}': {err:#}"));
                }
            }
        }

        if restore_displays {
            for mode in &details.displays {
                if let Err(err) = self.display.apply_mode(mode) {
                    errors.push(format!(
                        "restaurar modo {} {}x{}@{}Hz: {err:#}",
                        mode.device, mode.width, mode.height, mode.refresh_hz
                    ));
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(anyhow!(errors.join("; ")))
        }
    }

    fn decode_snapshot(snapshot: &ProfileSnapshot) -> Result<SnapshotDetails> {
        serde_json::from_value(snapshot.details.clone())
            .map_err(|err| ProfilesError::InvalidSnapshot(err.to_string()).into())
    }

    fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn lock_operation(&self) -> MutexGuard<'_, ()> {
        self.operation_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }
}

impl ProfileBackend for ProfileManager {
    fn list_profiles(&self) -> Result<Vec<String>> {
        Ok(self.profiles.keys().cloned().collect())
    }

    fn apply(&self, profile: &ProfileConfig, dry_run: bool) -> Result<ProfileApplyReport> {
        let name = self
            .profiles
            .iter()
            .find(|(_, configured)| *configured == profile)
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| {
                if profile.description.trim().is_empty() {
                    "custom".to_string()
                } else {
                    profile.description.clone()
                }
            });
        self.apply_with_name(profile, &name, dry_run)
    }

    fn revert_profile(&self) -> Result<()> {
        self.revert_last()
    }

    fn snapshot_current(&self) -> Result<Option<ProfileSnapshot>> {
        self.snapshot_now()
    }
}
