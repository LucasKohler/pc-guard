pub mod config;
pub mod ports;
pub mod protocol;
pub mod state;
pub mod thermal;

pub use config::AppConfig;
pub use protocol::{IpcCommand, IpcRequest, IpcResponse, IPC_VERSION};
pub use state::{ProfileSnapshot, State, StateStore};
pub use thermal::{
    ComponentEvaluation, FanComponent, FanEvaluation, FanSample, ThermalEngine, ThermalEvaluation,
    ThermalEvent, ThermalSample, ThermalSeverity,
};
