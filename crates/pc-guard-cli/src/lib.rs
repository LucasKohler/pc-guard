use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use clap::{Parser, Subcommand};
use pc_guard_core::config::{AppConfig, ConfigError};
use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{connect_named_pipe, IpcClient, IpcError, DEFAULT_PIPE_NAME};
use serde_json::Value;
use thiserror::Error;

pub const SERVICE_NAME: &str = "pc-guard";

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Parser, PartialEq)]
#[command(
    name = "pc-guard",
    version,
    about = "Controle e diagnóstico do daemon pc-guard"
)]
pub struct Cli {
    /// Nome do Named Pipe do daemon
    #[arg(long, global = true, default_value = DEFAULT_PIPE_NAME, value_name = "PIPE")]
    pub pipe: String,

    /// Caminho do arquivo de configuração
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum Command {
    /// Consulta o estado do daemon
    Status,

    /// Gerencia os perfis de setup
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },

    /// Gerencia a configuração local e a recarga no daemon
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Envia um alerta de teste
    TestAlert {
        /// Mensagem personalizada do alerta
        #[arg(long, value_name = "TEXTO")]
        message: Option<String>,
    },

    /// Gerencia o serviço do Windows
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum ProfileAction {
    /// Lista os perfis disponíveis
    List,

    /// Aplica um perfil de setup
    Apply {
        /// Nome do perfil
        #[arg(value_name = "NAME")]
        name: String,

        /// Simula a aplicação sem alterar o sistema
        #[arg(long)]
        dry_run: bool,
    },

    /// Reverte o último perfil aplicado
    Revert,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum ConfigAction {
    /// Cria um arquivo de configuração inicial
    Init {
        /// Sobrescreve um arquivo de configuração existente
        #[arg(long)]
        force: bool,
    },

    /// Valida o arquivo de configuração
    Validate,

    /// Pede ao daemon para recarregar a configuração
    Reload,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum ServiceAction {
    /// Instala o serviço do Windows
    Install {
        /// Executável do daemon (padrão: pc-guard-daemon.exe ao lado deste binário)
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
    },

    /// Remove o serviço do Windows
    Uninstall,

    /// Mostra o estado do serviço do Windows
    Status,
}

#[derive(Debug, Error)]
pub enum CliError {
    #[error("Named Pipe '{pipe}' indisponível: {source}\nO daemon pc-guard está em execução?")]
    PipeUnavailable {
        pipe: String,
        #[source]
        source: IpcError,
    },

    #[error("falha de comunicação com o daemon pelo Named Pipe '{pipe}': {source}")]
    Ipc {
        pipe: String,
        #[source]
        source: IpcError,
    },

    #[error("o daemon retornou erro: {message}")]
    Daemon { message: String },

    #[error("configuração '{path}': {source}")]
    Config {
        path: PathBuf,
        #[source]
        source: ConfigError,
    },

    #[error("configuração já existe em '{path}'; use --force para sobrescrever")]
    ConfigExists { path: PathBuf },

    #[error("{0}")]
    ConfigIo(String),

    #[error("serviço: {0}")]
    Service(String),

    #[error("não foi possível iniciar o runtime assíncrono: {0}")]
    Runtime(String),
}

impl Cli {
    pub fn config_path(&self) -> Result<PathBuf, CliError> {
        match &self.config {
            Some(path) => Ok(path.clone()),
            None => default_config_path().ok_or_else(|| {
                CliError::ConfigIo(
                    "não foi possível determinar o diretório de configuração; use --config <PATH>"
                        .to_string(),
                )
            }),
        }
    }
}

pub fn default_config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "Kohler", "pc-guard")
        .map(|dirs| dirs.config_dir().join("config.toml"))
}

pub fn run(cli: Cli) -> Result<(), CliError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| CliError::Runtime(err.to_string()))?;
    runtime.block_on(run_async(cli))
}

pub async fn run_async(cli: Cli) -> Result<(), CliError> {
    let Cli {
        pipe,
        config,
        command,
    } = cli;

    match command {
        Command::Status => {
            let payload = send_ipc(&pipe, IpcCommand::GetStatus).await?;
            print_payload(payload, "status: ok")
        }
        Command::Profile { action } => match action {
            ProfileAction::List => {
                let payload = send_ipc(&pipe, IpcCommand::ListProfiles).await?;
                print_profile_list(payload)
            }
            ProfileAction::Apply { name, dry_run } => {
                let payload = send_ipc(
                    &pipe,
                    IpcCommand::ApplyProfile {
                        name: name.clone(),
                        dry_run,
                    },
                )
                .await?;
                let fallback = if dry_run {
                    format!("Perfil '{name}' simulado (dry-run) com sucesso.")
                } else {
                    format!("Perfil '{name}' aplicado com sucesso.")
                };
                print_payload(payload, &fallback)
            }
            ProfileAction::Revert => {
                let payload = send_ipc(&pipe, IpcCommand::RevertProfile).await?;
                print_payload(payload, "Perfil anterior revertido com sucesso.")
            }
        },
        Command::Config { action } => match action {
            ConfigAction::Init { force } => {
                handle_config_init(config.as_deref(), force)
            }
            ConfigAction::Validate => handle_config_validate(config.as_deref()),
            ConfigAction::Reload => {
                let payload = send_ipc(&pipe, IpcCommand::ReloadConfig).await?;
                print_payload(payload, "Configuração recarregada.")
            }
        },
        Command::TestAlert { message } => {
            let payload = send_ipc(&pipe, IpcCommand::SendTestAlert { message }).await?;
            print_payload(payload, "Alerta de teste enviado.")
        }
        Command::Service { action } => handle_service(action),
    }
}

fn handle_config_init(config: Option<&Path>, force: bool) -> Result<(), CliError> {
    let path = match config {
        Some(path) => path.to_path_buf(),
        None => default_config_path().ok_or_else(|| {
            CliError::ConfigIo(
                "não foi possível determinar o diretório de configuração; use --config <PATH>"
                    .to_string(),
            )
        })?,
    };

    if path.exists() && !force {
        return Err(CliError::ConfigExists { path });
    }

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|err| {
            CliError::ConfigIo(format!(
                "não foi possível criar o diretório '{}': {err}",
                parent.display()
            ))
        })?;
    }

    let config = AppConfig::default_starter();
    config.validate().map_err(|source| CliError::Config {
        path: path.clone(),
        source,
    })?;
    let mut toml = config.to_toml_string().map_err(|source| CliError::Config {
        path: path.clone(),
        source,
    })?;
    if !toml.ends_with('\n') {
        toml.push('\n');
    }

    fs::write(&path, toml).map_err(|err| {
        CliError::ConfigIo(format!(
            "não foi possível escrever '{}': {err}",
            path.display()
        ))
    })?;
    println!("Configuração criada em {}", path.display());
    Ok(())
}

fn handle_config_validate(config: Option<&Path>) -> Result<(), CliError> {
    let path = match config {
        Some(path) => path.to_path_buf(),
        None => default_config_path().ok_or_else(|| {
            CliError::ConfigIo(
                "não foi possível determinar o diretório de configuração; use --config <PATH>"
                    .to_string(),
            )
        })?,
    };

    let parsed = AppConfig::load(&path).map_err(|source| CliError::Config {
        path: path.clone(),
        source,
    })?;
    println!(
        "Configuração válida: {} ({} perfil(is))",
        path.display(),
        parsed.profiles.len()
    );
    Ok(())
}

async fn send_ipc(pipe: &str, command: IpcCommand) -> Result<Option<Value>, CliError> {
    let stream = connect_named_pipe(pipe)
        .await
        .map_err(|source| CliError::PipeUnavailable {
            pipe: pipe.to_string(),
            source,
        })?;
    let mut client = IpcClient::new(stream);
    let seq = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let request = IpcRequest::new(format!("cli-{}-{seq}", std::process::id()), command);
    let response: IpcResponse = client
        .request(request)
        .await
        .map_err(|source| CliError::Ipc {
            pipe: pipe.to_string(),
            source,
        })?;
    if response.ok {
        Ok(response.payload)
    } else {
        Err(CliError::Daemon {
            message: response
                .error
                .unwrap_or_else(|| "erro sem descrição retornado pelo daemon".to_string()),
        })
    }
}

fn print_payload(payload: Option<Value>, fallback: &str) -> Result<(), CliError> {
    match payload {
        Some(value) => {
            let text = serde_json::to_string_pretty(&value)
                .map_err(|err| CliError::ConfigIo(format!("falha ao formatar resposta: {err}")))?;
            println!("{text}");
        }
        None => println!("{fallback}"),
    }
    Ok(())
}

fn print_profile_list(payload: Option<Value>) -> Result<(), CliError> {
    match payload {
        Some(Value::Array(items)) => print_profile_items(items),
        Some(Value::Object(mut map)) => match map.remove("profiles") {
            Some(Value::Array(items)) => print_profile_items(items),
            Some(other) => print_payload(Some(other), "Nenhum perfil disponível."),
            None => print_payload(Some(Value::Object(map)), "Nenhum perfil disponível."),
        },
        Some(other) => print_payload(Some(other), "Nenhum perfil disponível."),
        None => print_payload(None, "Nenhum perfil disponível."),
    }
}

fn print_profile_items(items: Vec<Value>) -> Result<(), CliError> {
    if items.is_empty() {
        println!("Nenhum perfil disponível.");
        return Ok(());
    }
    for item in items {
        match item {
            Value::String(name) => println!("{name}"),
            other => println!("{other}"),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn handle_service(action: ServiceAction) -> Result<(), CliError> {
    use std::ffi::OsString;

    use windows_service::service::{
        ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType, ServiceState,
        ServiceType,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    match action {
        ServiceAction::Install { binary } => {
            let binary = match binary {
                Some(path) => path,
                None => default_service_binary()?,
            };
            if !binary.is_file() {
                return Err(CliError::Service(format!(
                    "executável do daemon não encontrado em '{}'; use --binary <PATH>",
                    binary.display()
                )));
            }

            let manager = ServiceManager::local_computer(
                None::<&str>,
                ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
            )
            .map_err(|err| {
                CliError::Service(format!(
                    "não foi possível abrir o gerenciador de serviços do Windows (execute como Administrador): {err}"
                ))
            })?;

            let info = ServiceInfo {
                name: OsString::from(SERVICE_NAME),
                display_name: OsString::from("pc-guard"),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: binary.clone(),
                launch_arguments: Vec::<OsString>::new(),
                dependencies: Vec::new(),
                account_name: None,
                account_password: None,
            };

            manager
                .create_service(&info, ServiceAccess::QUERY_STATUS)
                .map_err(|err| {
                    CliError::Service(format!(
                        "não foi possível instalar o serviço '{}': {err}",
                        SERVICE_NAME
                    ))
                })?;
            println!(
                "Serviço '{}' instalado usando '{}'.",
                SERVICE_NAME,
                binary.display()
            );
            Ok(())
        }
        ServiceAction::Uninstall => {
            let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
                .map_err(|err| {
                    CliError::Service(format!(
                        "não foi possível abrir o gerenciador de serviços do Windows (execute como Administrador): {err}"
                    ))
                })?;
            let service = manager
                .open_service(
                    SERVICE_NAME,
                    ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
                )
                .map_err(|err| {
                    CliError::Service(format!(
                        "serviço '{}' não está instalado ou sem permissão: {err}",
                        SERVICE_NAME
                    ))
                })?;

            if let Ok(status) = service.query_status() {
                if status.current_state != ServiceState::Stopped {
                    let _ = service.stop();
                }
            }

            service.delete().map_err(|err| {
                CliError::Service(format!(
                    "não foi possível remover o serviço '{}': {err}",
                    SERVICE_NAME
                ))
            })?;
            println!("Serviço '{}' removido.", SERVICE_NAME);
            Ok(())
        }
        ServiceAction::Status => {
            let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
                .map_err(|err| {
                    CliError::Service(format!(
                        "não foi possível abrir o gerenciador de serviços do Windows: {err}"
                    ))
                })?;
            let service = manager
                .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)
                .map_err(|err| {
                    CliError::Service(format!(
                        "serviço '{}' não está instalado ou sem permissão: {err}",
                        SERVICE_NAME
                    ))
                })?;
            let status = service.query_status().map_err(|err| {
                CliError::Service(format!(
                    "não foi possível consultar o serviço '{}': {err}",
                    SERVICE_NAME
                ))
            })?;
            println!(
                "Serviço '{}': {}",
                SERVICE_NAME,
                state_label(status.current_state)
            );
            Ok(())
        }
    }
}

#[cfg(windows)]
fn default_service_binary() -> Result<PathBuf, CliError> {
    let exe = std::env::current_exe().map_err(|err| {
        CliError::Service(format!(
            "não foi possível localizar o executável atual: {err}"
        ))
    })?;
    let dir = exe.parent().ok_or_else(|| {
        CliError::Service("executável atual sem diretório pai".to_string())
    })?;
    Ok(dir.join("pc-guard-daemon.exe"))
}

#[cfg(windows)]
fn state_label(state: windows_service::service::ServiceState) -> &'static str {
    use windows_service::service::ServiceState;

    match state {
        ServiceState::Stopped => "parado",
        ServiceState::StartPending => "iniciando",
        ServiceState::StopPending => "parando",
        ServiceState::Running => "em execução",
        ServiceState::ContinuePending => "continuando",
        ServiceState::PausePending => "pausando",
        ServiceState::Paused => "pausado",
    }
}

#[cfg(not(windows))]
fn handle_service(_action: ServiceAction) -> Result<(), CliError> {
    Err(CliError::Service(
        "gerenciamento de serviço disponível apenas no Windows".to_string(),
    ))
}
