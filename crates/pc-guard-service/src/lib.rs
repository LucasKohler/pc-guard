//! Serviço Windows (e modo console) do daemon pc-guard.
//!
//! Compõe coleta de energia (`pc-guard-power`), telemetria
//! (`pc-guard-telemetry`), alertas (`pc-guard-notify`), perfis
//! (`pc-guard-profiles`) e o servidor IPC (`pc-guard-ipc`).

pub mod app;
pub mod args;
pub mod daemon;
pub mod paths;
pub mod session;
pub mod sink;

#[cfg(windows)]
pub mod windows_service;

pub use args::{run_cli_main, CliArgs};
pub use daemon::{
    AlertSinkFactory, Clock, Daemon, DaemonDependencies, DaemonOptions, FixedAlertSinkFactory,
    PowerMonitor, ShutdownHandle, SystemClock,
};
pub use paths::{
    alert_queue_path_for, default_allowed_user_sid, default_config_path, default_pipe_name,
    state_path_for, SERVICE_NAME,
};
pub use sink::{
    DegradedTelegramSink, LogAlertSink, ManagedAlertSink, SystemAlertSinkFactory,
    TelegramManagedSink,
};
