use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use pc_guard_core::config::AppConfig;
use tracing_subscriber::fmt::MakeWriter;

use crate::daemon::{Daemon, DaemonDependencies, DaemonOptions};

#[derive(Clone)]
struct FileAndStderr {
    path: PathBuf,
}

struct FileAndStderrWriter {
    path: PathBuf,
}

impl<'a> MakeWriter<'a> for FileAndStderr {
    type Writer = FileAndStderrWriter;

    fn make_writer(&'a self) -> Self::Writer {
        FileAndStderrWriter {
            path: self.path.clone(),
        }
    }
}

impl Write for FileAndStderrWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        let text = String::from_utf8_lossy(buf);
        for line in text.lines() {
            if !line.is_empty() {
                let _ = pc_guard_core::RotatingLog::new(&self.path, 1_048_576).append(line);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().flush()
    }
}

pub fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .or_else(|_| tracing_subscriber::EnvFilter::try_new(level))
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let writer = FileAndStderr {
        path: pc_guard_core::default_log_path(),
    };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .try_init();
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
