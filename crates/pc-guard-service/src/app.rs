use std::time::Duration;

use anyhow::{Context, Result};
use pc_guard_core::config::AppConfig;

use crate::daemon::{Daemon, DaemonDependencies, DaemonOptions};

pub fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .or_else(|_| tracing_subscriber::EnvFilter::try_new(level))
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

pub fn build_system_daemon(options: &DaemonOptions) -> Result<Daemon> {
    let config = AppConfig::load(&options.config_path).with_context(|| {
        format!(
            "falha ao carregar configuração '{}'",
            options.config_path.display()
        )
    })?;
    init_tracing(&config.general.log_level);
    let deps = DaemonDependencies::system(&config, &options.config_path)?;
    Daemon::new(options.clone(), deps)
}

pub fn run_console(options: DaemonOptions) -> Result<()> {
    let daemon = build_system_daemon(&options)?;
    let shutdown = daemon.shutdown_handle();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("falha ao criar runtime assíncrono do daemon")?;
    let run_result = runtime.block_on(async move {
        let mut run = Box::pin(daemon.run());
        tokio::select! {
            result = run.as_mut() => result,
            _ = tokio::signal::ctrl_c() => {
                shutdown.shutdown();
                run.await
            }
        }
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    run_result
}
