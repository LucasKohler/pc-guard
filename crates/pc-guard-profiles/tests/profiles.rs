use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use pc_guard_core::config::{AppLaunch, DisplayTarget, ProfileConfig};
use pc_guard_core::ports::ProfileBackend;
use pc_guard_core::state::StateStore;
use pc_guard_profiles::{
    DisplayBackend, DisplayMode, PowerBackend, ProcessBackend, ProfileManager, ProfilesError,
    SnapshotDetails,
};

#[derive(Default)]
struct MockPowerState {
    plan: Option<String>,
    set_calls: Vec<String>,
    fail_on: Option<String>,
}

struct MockPower {
    inner: Arc<Mutex<MockPowerState>>,
}

impl MockPower {
    fn new(plan: Option<&str>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MockPowerState {
                plan: plan.map(str::to_string),
                ..Default::default()
            })),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockPowerState> {
        self.inner.lock().unwrap()
    }
}

impl PowerBackend for MockPower {
    fn current_plan(&self) -> anyhow::Result<Option<String>> {
        Ok(self.state().plan.clone())
    }

    fn set_plan(&self, plan: &str) -> anyhow::Result<()> {
        let mut state = self.state();
        if state.fail_on.as_deref() == Some(plan) {
            anyhow::bail!("falha simulada ao definir plano {plan}");
        }
        state.set_calls.push(plan.to_string());
        state.plan = Some(plan.to_string());
        Ok(())
    }
}

#[derive(Default)]
struct MockDisplayState {
    supported: HashMap<String, Vec<DisplayMode>>,
    current: BTreeMap<String, DisplayMode>,
    apply_calls: Vec<DisplayMode>,
    fail_on: Option<DisplayMode>,
}

struct MockDisplay {
    inner: Arc<Mutex<MockDisplayState>>,
}

impl MockDisplay {
    fn new(current: Vec<DisplayMode>) -> Self {
        let current = current
            .into_iter()
            .map(|mode| (mode.device.clone(), mode))
            .collect();
        Self {
            inner: Arc::new(Mutex::new(MockDisplayState {
                current,
                ..Default::default()
            })),
        }
    }

    fn support(&self, modes: Vec<DisplayMode>) {
        let mut state = self.inner.lock().unwrap();
        for mode in modes {
            state
                .supported
                .entry(mode.device.clone())
                .or_default()
                .push(mode);
        }
    }

    fn fail_on(&self, mode: DisplayMode) {
        self.inner.lock().unwrap().fail_on = Some(mode);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockDisplayState> {
        self.inner.lock().unwrap()
    }

    fn current_sorted(&self) -> Vec<DisplayMode> {
        self.state().current.values().cloned().collect()
    }
}

impl DisplayBackend for MockDisplay {
    fn list_modes(&self, device: &str) -> anyhow::Result<Vec<DisplayMode>> {
        Ok(self
            .state()
            .supported
            .get(device)
            .cloned()
            .unwrap_or_default())
    }

    fn current_modes(&self) -> anyhow::Result<Vec<DisplayMode>> {
        Ok(self.current_sorted())
    }

    fn apply_mode(&self, mode: &DisplayMode) -> anyhow::Result<()> {
        let mut state = self.state();
        if state.fail_on.as_ref() == Some(mode) {
            anyhow::bail!(
                "falha simulada ao aplicar {} {}x{}@{}Hz",
                mode.device,
                mode.width,
                mode.height,
                mode.refresh_hz
            );
        }
        state.apply_calls.push(mode.clone());
        state.current.insert(mode.device.clone(), mode.clone());
        Ok(())
    }
}

#[derive(Default)]
struct MockProcessState {
    closed: Vec<String>,
    launched: Vec<AppLaunch>,
}

struct MockProcess {
    inner: Arc<Mutex<MockProcessState>>,
}

impl MockProcess {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(MockProcessState::default())),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockProcessState> {
        self.inner.lock().unwrap()
    }
}

impl ProcessBackend for MockProcess {
    fn close_app(&self, app: &str) -> anyhow::Result<()> {
        self.state().closed.push(app.to_string());
        Ok(())
    }

    fn launch_app(&self, app: &AppLaunch) -> anyhow::Result<()> {
        self.state().launched.push(app.clone());
        Ok(())
    }
}

fn mode(device: &str, width: u32, height: u32, refresh_hz: u32) -> DisplayMode {
    DisplayMode {
        device: device.to_string(),
        width,
        height,
        refresh_hz,
    }
}

fn full_profile() -> ProfileConfig {
    ProfileConfig {
        description: "Sessão de jogos".to_string(),
        power_plan: Some("Alto desempenho".to_string()),
        displays: vec![
            DisplayTarget {
                name: "Principal".to_string(),
                device: r"\\.\DISPLAY1".to_string(),
                width: 2560,
                height: 1440,
                refresh_hz: 144,
            },
            DisplayTarget {
                name: "Secundário".to_string(),
                device: r"\\.\DISPLAY2".to_string(),
                width: 1920,
                height: 1080,
                refresh_hz: 120,
            },
        ],
        launch_apps: vec![AppLaunch {
            name: "Steam".to_string(),
            executable: "steam.exe".to_string(),
            args: vec!["-bigpicture".to_string()],
        }],
        close_apps: vec!["discord".to_string()],
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    state_store: StateStore,
    power: Arc<MockPower>,
    display: Arc<MockDisplay>,
    process: Arc<MockProcess>,
    manager: ProfileManager,
}

fn fixture(profiles: BTreeMap<String, ProfileConfig>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let state_store = StateStore::new(dir.path().join("state.json"));

    let power = Arc::new(MockPower::new(Some("Equilibrado")));
    let display = Arc::new(MockDisplay::new(vec![
        mode(r"\\.\DISPLAY1", 1920, 1080, 60),
        mode(r"\\.\DISPLAY2", 1280, 720, 60),
    ]));
    display.support(vec![
        mode(r"\\.\DISPLAY1", 1920, 1080, 60),
        mode(r"\\.\DISPLAY1", 2560, 1440, 144),
        mode(r"\\.\DISPLAY2", 1280, 720, 60),
        mode(r"\\.\DISPLAY2", 1920, 1080, 120),
    ]);
    let process = Arc::new(MockProcess::new());

    let manager = ProfileManager::new(
        profiles,
        power.clone(),
        display.clone(),
        process.clone(),
    )
    .with_state_store(state_store.clone());

    Fixture {
        _dir: dir,
        state_store,
        power,
        display,
        process,
        manager,
    }
}

fn default_profiles(profile: ProfileConfig) -> BTreeMap<String, ProfileConfig> {
    let mut profiles = BTreeMap::new();
    profiles.insert("jogo".to_string(), profile);
    profiles
}

#[test]
fn apply_profile_applies_all_steps_and_saves_previous_snapshot() {
    let profile = full_profile();
    let fx = fixture(default_profiles(profile.clone()));

    let report = fx
        .manager
        .apply_profile("jogo", false)
        .expect("perfil válido deve ser aplicado");

    assert!(!report.dry_run);
    assert!(!report.actions.is_empty());

    assert_eq!(fx.power.state().plan.as_deref(), Some("Alto desempenho"));
    assert_eq!(
        fx.display.current_sorted(),
        vec![
            mode(r"\\.\DISPLAY1", 2560, 1440, 144),
            mode(r"\\.\DISPLAY2", 1920, 1080, 120),
        ]
    );
    assert_eq!(fx.process.state().closed, vec!["discord"]);
    assert_eq!(
        fx.process.state().launched,
        vec![profile.launch_apps[0].clone()]
    );

    let state = fx.state_store.load().unwrap();
    assert_eq!(state.active_profile.as_deref(), Some("jogo"));
    let snapshot = state
        .previous_snapshot
        .expect("snapshot prévio deve ser salvo no estado");
    assert_eq!(snapshot.profile, "current");
    let details: SnapshotDetails = serde_json::from_value(snapshot.details.clone()).unwrap();
    assert_eq!(details.power_plan.as_deref(), Some("Equilibrado"));
    assert_eq!(
        details.displays,
        vec![
            mode(r"\\.\DISPLAY1", 1920, 1080, 60),
            mode(r"\\.\DISPLAY2", 1280, 720, 60),
        ]
    );
    assert_eq!(fx.manager.last_snapshot(), Some(snapshot));
    assert_eq!(fx.manager.active_profile().as_deref(), Some("jogo"));
}

#[test]
fn dry_run_reports_actions_without_side_effects() {
    let profile = full_profile();
    let fx = fixture(default_profiles(profile));

    let report = fx
        .manager
        .apply_profile("jogo", true)
        .expect("dry-run de perfil válido deve funcionar");

    assert!(report.dry_run);
    assert!(report.actions.iter().any(|a| a.contains("Alto desempenho")));
    assert!(report.actions.iter().any(|a| a.contains("2560x1440@144")));
    assert!(report.actions.iter().any(|a| a.contains("discord")));
    assert!(report.actions.iter().any(|a| a.contains("steam.exe")));

    assert_eq!(fx.power.state().plan.as_deref(), Some("Equilibrado"));
    assert!(fx.power.state().set_calls.is_empty());
    assert_eq!(
        fx.display.current_sorted(),
        vec![
            mode(r"\\.\DISPLAY1", 1920, 1080, 60),
            mode(r"\\.\DISPLAY2", 1280, 720, 60),
        ]
    );
    assert!(fx.display.state().apply_calls.is_empty());
    assert!(fx.process.state().closed.is_empty());
    assert!(fx.process.state().launched.is_empty());

    let state = fx.state_store.load().unwrap();
    assert_eq!(state.active_profile, None);
    assert_eq!(state.previous_snapshot, None);
    assert_eq!(fx.manager.last_snapshot(), None);
}

#[test]
fn unsupported_display_mode_is_rejected_without_side_effects() {
    let profile = ProfileConfig {
        description: "Modo inexistente".to_string(),
        power_plan: Some("Alto desempenho".to_string()),
        displays: vec![DisplayTarget {
            name: "Principal".to_string(),
            device: r"\\.\DISPLAY1".to_string(),
            width: 2560,
            height: 1440,
            refresh_hz: 165,
        }],
        launch_apps: vec![AppLaunch {
            name: "Steam".to_string(),
            executable: "steam.exe".to_string(),
            args: vec![],
        }],
        close_apps: vec!["discord".to_string()],
    };
    let fx = fixture(default_profiles(profile));

    let err = fx
        .manager
        .apply_profile("jogo", false)
        .expect_err("modo não suportado deve ser rejeitado");

    let profiles_err = err
        .downcast_ref::<ProfilesError>()
        .expect("erro deve ser ProfilesError");
    assert!(matches!(
        profiles_err,
        ProfilesError::UnsupportedDisplayMode {
            device,
            width: 2560,
            height: 1440,
            refresh_hz: 165
        } if device == r"\\.\DISPLAY1"
    ));

    assert_eq!(fx.power.state().plan.as_deref(), Some("Equilibrado"));
    assert!(fx.power.state().set_calls.is_empty());
    assert_eq!(
        fx.display.current_sorted(),
        vec![
            mode(r"\\.\DISPLAY1", 1920, 1080, 60),
            mode(r"\\.\DISPLAY2", 1280, 720, 60),
        ]
    );
    assert!(fx.display.state().apply_calls.is_empty());
    assert!(fx.process.state().closed.is_empty());
    assert!(fx.process.state().launched.is_empty());
    let state = fx.state_store.load().unwrap();
    assert_eq!(state.active_profile, None);
    assert_eq!(state.previous_snapshot, None);
}

#[test]
fn display_failure_rolls_back_power_plan_and_displays() {
    let profile = full_profile();
    let fx = fixture(default_profiles(profile));
    fx.display
        .fail_on(mode(r"\\.\DISPLAY2", 1920, 1080, 120));

    let err = fx
        .manager
        .apply_profile("jogo", false)
        .expect_err("falha de display deve abortar a aplicação");

    assert!(
        format!("{err:#}").contains("falha simulada ao aplicar"),
        "erro inesperado: {err:#}"
    );

    assert_eq!(
        fx.power.state().plan.as_deref(),
        Some("Equilibrado"),
        "plano de energia anterior deve ser restaurado"
    );
    assert_eq!(
        fx.display.current_sorted(),
        vec![
            mode(r"\\.\DISPLAY1", 1920, 1080, 60),
            mode(r"\\.\DISPLAY2", 1280, 720, 60),
        ],
        "monitores anteriores devem ser restaurados"
    );
    assert!(fx.process.state().closed.is_empty());
    assert!(fx.process.state().launched.is_empty());

    let state = fx.state_store.load().unwrap();
    assert_eq!(state.active_profile, None);
    assert_eq!(state.previous_snapshot, None);
}

#[test]
fn revert_profile_restores_previous_snapshot_and_clears_state() {
    let profile = full_profile();
    let fx = fixture(default_profiles(profile));
    fx.manager.apply_profile("jogo", false).unwrap();

    fx.manager
        .revert_profile()
        .expect("revert deve restaurar snapshot anterior");

    assert_eq!(fx.power.state().plan.as_deref(), Some("Equilibrado"));
    assert_eq!(
        fx.display.current_sorted(),
        vec![
            mode(r"\\.\DISPLAY1", 1920, 1080, 60),
            mode(r"\\.\DISPLAY2", 1280, 720, 60),
        ]
    );
    let state = fx.state_store.load().unwrap();
    assert_eq!(state.active_profile, None);
    assert_eq!(state.previous_snapshot, None);

    let err = fx
        .manager
        .revert_profile()
        .expect_err("sem snapshot, revert deve falhar");
    assert!(err.downcast_ref::<ProfilesError>().is_some());
}
