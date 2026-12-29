//! Máquina de estado e apresentação da bandeja do pc-guard.

pub mod menu;
pub mod notify;
pub mod state;
pub mod transport;
pub mod worker;

pub use menu::NativeTrayMenu;
pub use notify::show_balloon;
pub use state::{
    parsec_apply_message, parsec_failure_message, parsec_restore_message, switch_failure_message,
    switch_start_message, switch_success_message, ActionOutcome, Health, MenuAction, MenuEntry,
    MenuModel, PollOutcome, ProfileMenuItem, StatusReport, TrayController, TrayState, TrayView,
};
pub use transport::{IpcTransport, PipeTransport, TransportError};
pub use worker::{run_session_worker, SessionNotify};
