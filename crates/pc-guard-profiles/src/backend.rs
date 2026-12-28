use pc_guard_core::config::AppLaunch;

use crate::types::DisplayMode;

pub trait PowerBackend: Send + Sync {
    fn current_plan(&self) -> anyhow::Result<Option<String>>;
    fn set_plan(&self, plan: &str) -> anyhow::Result<()>;

    fn validate_plan(&self, _plan: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

pub trait DisplayBackend: Send + Sync {
    fn list_modes(&self, device: &str) -> anyhow::Result<Vec<DisplayMode>>;
    fn current_modes(&self) -> anyhow::Result<Vec<DisplayMode>>;
    fn apply_mode(&self, mode: &DisplayMode) -> anyhow::Result<()>;
}

pub trait ProcessBackend: Send + Sync {
    fn close_app(&self, app: &str) -> anyhow::Result<()>;
    fn launch_app(&self, app: &AppLaunch) -> anyhow::Result<()>;
}
