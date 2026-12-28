pub mod config;
pub mod modes;
pub mod ports;
pub mod protocol;
pub mod state;
pub mod thermal;

pub use config::AppConfig;
pub use modes::{
    DiscordMuteApp, DiscordMuteConfig, DisplayModeConfig, HindsightConfig, ModesConfig,
    OpenBotConfig, ParsecConfig, PieceConfig, PieceKind,
};
pub use protocol::{IpcCommand, IpcRequest, IpcResponse, IPC_VERSION};
pub use state::{ProfileSnapshot, State, StateStore};
pub use thermal::{
    ComponentEvaluation, FanComponent, FanEvaluation, FanSample, ThermalEngine, ThermalEvaluation,
    ThermalEvent, ThermalSample, ThermalSeverity,
};
