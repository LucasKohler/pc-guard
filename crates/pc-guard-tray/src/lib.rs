//! Máquina de estado e apresentação da bandeja do pc-guard.

pub mod menu;
pub mod state;
pub mod transport;
pub mod worker;

pub use menu::NativeTrayMenu;
pub use state::{
    ActionOutcome, Health, MenuAction, MenuEntry, MenuModel, PollOutcome, ProfileMenuItem,
    StatusReport, TrayController, TrayState, TrayView,
};
pub use transport::{IpcTransport, PipeTransport, TransportError};
