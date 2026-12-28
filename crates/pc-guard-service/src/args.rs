use std::ffi::OsString;
use std::path::PathBuf;
#[cfg(windows)]
use std::sync::OnceLock;

use anyhow::{Context, Result};
use clap::Parser;

use crate::daemon::DaemonOptions;
use crate::paths::{
    default_allowed_user_sid, default_config_path, default_pipe_name,
};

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

    /// SID do usuário autorizado a conectar ao Named Pipe
    #[arg(long, value_name = "SID")]
    pub allowed_user_sid: Option<String>,
}

impl CliArgs {
    pub fn into_options(self) -> DaemonOptions {
        DaemonOptions {
            config_path: self.config.unwrap_or_else(default_config_path),
            pipe_name: self.pipe.unwrap_or_else(default_pipe_name),
            allowed_user_sid: self.allowed_user_sid.or_else(default_allowed_user_sid),
        }
    }
}

pub fn try_parse_args<I, T>(args: I) -> Result<CliArgs>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    CliArgs::try_parse_from(args).map_err(|err| anyhow::anyhow!("argumentos inválidos: {err}"))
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
static SERVICE_BASE_OPTIONS: OnceLock<DaemonOptions> = OnceLock::new();

#[cfg(windows)]
fn store_service_base_options(options: DaemonOptions) {
    let _ = SERVICE_BASE_OPTIONS.set(options);
}

#[cfg(windows)]
fn service_base_options() -> DaemonOptions {
    SERVICE_BASE_OPTIONS
        .get()
        .cloned()
        .unwrap_or_else(DaemonOptions::from_env_defaults)
}

#[cfg(windows)]
fn run_service_mode(options: DaemonOptions) -> Result<()> {
    // O windows-service entrega os argumentos do SCM em service_main, mas
    // opções vindas da linha de comando do processo (ImagePath) precisam ser
    // preservadas como base.
    store_service_base_options(options);
    crate::windows_service::run_service_dispatcher()
}

#[cfg(not(windows))]
fn run_service_mode(_options: DaemonOptions) -> Result<()> {
    anyhow::bail!("modo serviço disponível apenas no Windows; use --console")
}

/// Interpreta os argumentos recebidos pelo `windows-service` no `service_main`.
///
/// O primeiro elemento de `arguments` é o nome do serviço (estilo `argv[0]`) e
/// não deve ser precedido por outro nome de binário. Apenas opções explícitas
/// nos argumentos do SCM substituem a base capturada da linha de comando do
/// processo; campos ausentes mantêm a base (que já resolve env vars/padrões).
#[cfg(windows)]
pub fn service_options_from_arguments(arguments: &[OsString]) -> Result<DaemonOptions> {
    service_options_with_base(arguments, service_base_options())
}

#[cfg(windows)]
fn service_options_with_base(
    arguments: &[OsString],
    base: DaemonOptions,
) -> Result<DaemonOptions> {
    let parse_args: Vec<OsString> = if arguments.is_empty() {
        vec![OsString::from("pc-guard-daemon")]
    } else {
        arguments.to_vec()
    };
    let parsed =
        try_parse_args(parse_args).context("argumentos de inicialização do serviço")?;

    let mut options = base;
    if let Some(config) = parsed.config {
        options.config_path = config;
    }
    if let Some(pipe) = parsed.pipe {
        options.pipe_name = pipe;
    }
    if let Some(allowed_user_sid) = parsed.allowed_user_sid {
        options.allowed_user_sid = Some(allowed_user_sid);
    }
    Ok(options)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn service_options_from_arguments_aceita_nome_do_servico_como_argv0() {
        let options = service_options_from_arguments(&[OsString::from("pc-guard")])
            .expect("nome do serviço deve ser aceito como argv[0]");
        assert_eq!(options.config_path, default_config_path());
        assert_eq!(options.pipe_name, default_pipe_name());
        assert_eq!(options.allowed_user_sid, default_allowed_user_sid());
    }

    #[test]
    fn service_options_preserva_opcoes_da_linha_de_comando_do_processo() {
        let process_args = CliArgs::try_parse_from([
            "pc-guard-daemon.exe",
            "--config",
            r"C:\ProgramData\pc-guard\config.toml",
            "--pipe",
            r"\\.\pipe\pc-guard-processo",
            "--allowed-user-sid",
            "S-1-5-21-111-222-333-1001",
        ])
        .expect("parse da linha de comando do processo");
        let base = process_args.into_options();

        let options = service_options_with_base(&[OsString::from("pc-guard")], base)
            .expect("argumentos do SCM sem overrides devem preservar a base");
        assert_eq!(
            options.config_path,
            PathBuf::from(r"C:\ProgramData\pc-guard\config.toml")
        );
        assert_eq!(options.pipe_name, r"\\.\pipe\pc-guard-processo");
        assert_eq!(
            options.allowed_user_sid.as_deref(),
            Some("S-1-5-21-111-222-333-1001")
        );
    }

    #[test]
    fn service_options_aplica_apenas_overrides_explicitos_do_scm() {
        let process_args = CliArgs::try_parse_from([
            "pc-guard-daemon.exe",
            "--config",
            r"C:\ProgramData\pc-guard\config.toml",
            "--pipe",
            r"\\.\pipe\pc-guard-processo",
            "--allowed-user-sid",
            "S-1-5-21-111-222-333-1001",
        ])
        .expect("parse da linha de comando do processo");
        let base = process_args.into_options();

        let partial = service_options_with_base(
            &[
                OsString::from("pc-guard"),
                OsString::from("--pipe"),
                OsString::from(r"\\.\pipe\pc-guard-scm"),
            ],
            base.clone(),
        )
        .expect("override parcial do SCM");
        assert_eq!(
            partial.config_path,
            PathBuf::from(r"C:\ProgramData\pc-guard\config.toml")
        );
        assert_eq!(partial.pipe_name, r"\\.\pipe\pc-guard-scm");
        assert_eq!(
            partial.allowed_user_sid.as_deref(),
            Some("S-1-5-21-111-222-333-1001")
        );

        let overridden = service_options_with_base(
            &[
                OsString::from("pc-guard"),
                OsString::from("--config"),
                OsString::from(r"C:\SCM\config.toml"),
                OsString::from("--pipe"),
                OsString::from(r"\\.\pipe\pc-guard-scm"),
                OsString::from("--allowed-user-sid"),
                OsString::from("S-1-5-21-444-555-666-1002"),
            ],
            base,
        )
        .expect("overrides completos do SCM");
        assert_eq!(overridden.config_path, PathBuf::from(r"C:\SCM\config.toml"));
        assert_eq!(overridden.pipe_name, r"\\.\pipe\pc-guard-scm");
        assert_eq!(
            overridden.allowed_user_sid.as_deref(),
            Some("S-1-5-21-444-555-666-1002")
        );
    }
}
