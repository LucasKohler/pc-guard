pub mod backend;
pub mod error;
pub mod manager;
pub mod types;
#[cfg(windows)]
pub mod windows;

pub use backend::{DisplayBackend, PowerBackend, ProcessBackend};
pub use error::ProfilesError;
pub use manager::ProfileManager;
pub use types::{DisplayMode, SnapshotDetails, CURRENT_PROFILE_LABEL};
#[cfg(windows)]
pub use windows::{
    WindowsDisplayBackend, WindowsPowerBackend, WindowsProcessBackend,
};
