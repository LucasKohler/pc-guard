use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;

use crate::daemon::DaemonOptions;
use crate::paths::{default_config_path, default_pipe_name};

#[derive(Debug, Parser, PartialEq, Eq)]
#[command(
    name = "pc-guard-daemon",
    version,
    about = "Serviço Windows do daemon pc-guard"
)]
pub struct CliArgs {
    /// Executa em primeiro plano no console em vez de como serviço do Windows
    #[arg(long)]
    pub console: bool,

    /// Caminho do arquivo de configuração
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Nome do Named Pipe IPC
    #[arg(long, value_name = "PIPE")]
    pub pipe: Option<String>,
}

impl CliArgs {
    pub fn into_options(self) -> DaemonOptions {
        DaemonOptions {
            config_path: self.config.unwrap_or_else(default_config_path),
            pipe_name: self.pipe.unwrap_or_else(default_pipe_name),
        }
    }
}

pub fn try_parse_args<I, T>(args: I) -> Result<CliArgs>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    CliArgs::try_parse_from(args)
        .map_err(|err| anyhow::anyhow!("argumentos inválidos: {err}"))
}

pub fn run_cli_main() {
    let args = CliArgs::parse();
    let console = args.console;
    let options = args.into_options();
    let result = if console {
        crate::app::run_console(options)
    } else {
        run_service_mode(options)
    };
    if let Err(err) = result {
        eprintln!("erro: {err:#}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run_service_mode(_options: DaemonOptions) -> Result<()> {
    crate::windows_service::run_service_dispatcher()
}

#[cfg(not(windows))]
fn run_service_mode(_options: DaemonOptions) -> Result<()> {
    anyhow::bail!("modo serviço disponível apenas no Windows; use --console")
}

#[cfg(windows)]
pub fn service_options_from_arguments(arguments: &[OsString]) -> Result<DaemonOptions> {
    let args = std::iter::once(OsString::from("pc-guard-daemon"))
        .chain(arguments.iter().cloned());
    let parsed = try_parse_args(args).context("argumentos de inicialização do serviço")?;
    Ok(parsed.into_options())
}
