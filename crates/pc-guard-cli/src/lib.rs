use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use clap::{Parser, Subcommand};
use pc_guard_core::config::{AppConfig, ConfigError};
use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{connect_named_pipe, IpcClient, IpcError, DEFAULT_PIPE_NAME};
use serde_json::Value;
use thiserror::Error;

pub const SERVICE_NAME: &str = "pc-guard";

const DEFAULT_IPC_TIMEOUT: Duration = Duration::from_secs(5);
const IPC_TIMEOUT_ENV: &str = "PC_GUARD_IPC_TIMEOUT_MS";

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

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

        /// Entra no modo jogo mesmo com agentes do Orca ou workers ativos
        #[arg(long)]
        force: bool,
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

    #[error(
        "tempo limite de {timeout_ms} ms excedido aguardando resposta do daemon pelo Named Pipe '{pipe}'"
    )]
    IpcTimeout { pipe: String, timeout_ms: u64 },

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

    #[error(
        "config reload não aceita --config ('{path}'): o daemon recarrega o próprio arquivo configurado nele; remova --config"
    )]
    ConfigReloadWithConfig { path: PathBuf },

    #[error("{0}")]
    ConfigIo(String),

    #[error("serviço: {0}")]
    Service(String),

    #[error("não foi possível iniciar o runtime assíncrono: {0}")]
    Runtime(String),
}

impl Cli {
    pub fn config_path(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(default_config_path)
    }
}

pub fn default_config_path() -> PathBuf {
    program_data_dir().join("pc-guard").join("config.toml")
}

fn program_data_dir() -> PathBuf {
    std::env::var_os("PROGRAMDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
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
            ProfileAction::Apply {
                name,
                dry_run,
                force,
            } => {
                let timeout = if dry_run {
                    configured_ipc_timeout()
                } else {
                    Duration::from_secs(600)
                };
                let payload = send_ipc_with_timeout(
                    &pipe,
                    IpcCommand::ApplyProfile {
                        name: name.clone(),
                        dry_run,
                        force,
                    },
                    timeout,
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
                if let Some(path) = config.as_deref() {
                    return Err(CliError::ConfigReloadWithConfig {
                        path: path.to_path_buf(),
                    });
                }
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

fn resolve_config_path(config: Option<&Path>) -> PathBuf {
    config
        .map(Path::to_path_buf)
        .unwrap_or_else(default_config_path)
}

fn handle_config_init(config: Option<&Path>, force: bool) -> Result<(), CliError> {
    let path = resolve_config_path(config);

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

    write_config_file(&path, &toml, force)?;
    println!("Configuração criada em {}", path.display());
    Ok(())
}

fn write_config_file(path: &Path, content: &str, force: bool) -> Result<(), CliError> {
    if force {
        write_config_atomic_replace(path, content)
    } else {
        write_config_create_new(path, content)
    }
}

fn write_config_create_new(path: &Path, content: &str) -> Result<(), CliError> {
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(CliError::ConfigExists {
                path: path.to_path_buf(),
            });
        }
        Err(err) => {
            return Err(CliError::ConfigIo(format!(
                "não foi possível criar '{}': {err}",
                path.display()
            )));
        }
    };

    let write_result = (|| -> std::io::Result<()> {
        file.write_all(content.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(err) = write_result {
        let _ = fs::remove_file(path);
        return Err(CliError::ConfigIo(format!(
            "não foi possível gravar '{}': {err}",
            path.display()
        )));
    }
    Ok(())
}

fn write_config_atomic_replace(path: &Path, content: &str) -> Result<(), CliError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| {
            CliError::ConfigIo(format!(
                "caminho de configuração inválido (sem nome de arquivo): '{}'",
                path.display()
            ))
        })?
        .to_string_lossy()
        .into_owned();

    let (mut file, temp_path) = create_unique_temp_file(&parent, &file_name)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(content.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(CliError::ConfigIo(format!(
            "não foi possível gravar arquivo temporário para '{}': {err}",
            path.display()
        )));
    }

    if let Err(err) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(CliError::ConfigIo(format!(
            "não foi possível substituir '{}' atomicamente: {err}",
            path.display()
        )));
    }
    Ok(())
}

fn create_unique_temp_file(parent: &Path, file_name: &str) -> Result<(fs::File, PathBuf), CliError> {
    for _ in 0..32 {
        let unique = TEMP_FILE_COUNTER.fetch_add(1, Ordering::SeqCst);
        let temp_path = parent.join(format!(
            ".{file_name}.{}.{}.tmp",
            std::process::id(),
            unique
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((file, temp_path)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(CliError::ConfigIo(format!(
                    "não foi possível criar arquivo temporário em '{}': {err}",
                    parent.display()
                )));
            }
        }
    }
    Err(CliError::ConfigIo(format!(
        "não foi possível criar arquivo temporário único em '{}'",
        parent.display()
    )))
}

fn handle_config_validate(config: Option<&Path>) -> Result<(), CliError> {
    let path = resolve_config_path(config);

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

fn configured_ipc_timeout() -> Duration {
    std::env::var(IPC_TIMEOUT_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
        .unwrap_or(DEFAULT_IPC_TIMEOUT)
}

async fn send_ipc(pipe: &str, command: IpcCommand) -> Result<Option<Value>, CliError> {
    send_ipc_with_timeout(pipe, command, configured_ipc_timeout()).await
}

pub async fn send_ipc_with_timeout(
    pipe: &str,
    command: IpcCommand,
    timeout: Duration,
) -> Result<Option<Value>, CliError> {
    match tokio::time::timeout(timeout, send_ipc_inner(pipe, command)).await {
        Ok(result) => result,
        Err(_) => Err(CliError::IpcTimeout {
            pipe: pipe.to_string(),
            timeout_ms: timeout.as_millis() as u64,
        }),
    }
}

async fn send_ipc_inner(pipe: &str, command: IpcCommand) -> Result<Option<Value>, CliError> {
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
            let binary = absolutize_service_binary(&binary)?;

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

            let status = service.query_status().map_err(|err| {
                CliError::Service(format!(
                    "não foi possível consultar o estado do serviço '{}' antes de removê-lo: {err}",
                    SERVICE_NAME
                ))
            })?;
            let mut deletion_pending = false;
            if status.current_state != ServiceState::Stopped {
                match service.stop() {
                    Ok(_) => {
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(5);
                        loop {
                            match service.query_status() {
                                Ok(current)
                                    if current.current_state == ServiceState::Stopped =>
                                {
                                    break;
                                }
                                Ok(_) if std::time::Instant::now() >= deadline => {
                                    deletion_pending = true;
                                    break;
                                }
                                Ok(_) => {
                                    std::thread::sleep(std::time::Duration::from_millis(100));
                                }
                                Err(err) if is_service_not_active(&err) => break,
                                Err(_) if std::time::Instant::now() >= deadline => {
                                    deletion_pending = true;
                                    break;
                                }
                                Err(_) => {
                                    std::thread::sleep(std::time::Duration::from_millis(100));
                                }
                            }
                        }
                    }
                    Err(err) if is_service_not_active(&err) => {}
                    Err(err) => {
                        return Err(CliError::Service(format!(
                            "não foi possível parar o serviço '{}' antes de removê-lo: {err}",
                            SERVICE_NAME
                        )));
                    }
                }
            }

            service.delete().map_err(|err| {
                CliError::Service(format!(
                    "não foi possível remover o serviço '{}': {err}",
                    SERVICE_NAME
                ))
            })?;
            remove_tray_autostart_entries();

            if deletion_pending {
                println!(
                    "Serviço '{}' marcado para exclusão; a remoção ficará pendente até o serviço parar.",
                    SERVICE_NAME
                );
            } else {
                println!("Serviço '{}' removido.", SERVICE_NAME);
            }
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
fn absolutize_service_binary(path: &Path) -> Result<PathBuf, CliError> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|err| {
                CliError::Service(format!(
                    "não foi possível obter o diretório atual para resolver '{}': {err}",
                    path.display()
                ))
            })?
            .join(path)
    };

    if !candidate.is_file() {
        return Err(CliError::Service(format!(
            "executável do daemon não encontrado em '{}'; use --binary <PATH>",
            candidate.display()
        )));
    }

    let canonical = fs::canonicalize(&candidate).map_err(|err| {
        CliError::Service(format!(
            "não foi possível resolver o caminho absoluto de '{}': {err}",
            candidate.display()
        ))
    })?;
    Ok(strip_windows_verbatim_prefix(canonical))
}

#[cfg(windows)]
fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(windows)]
fn is_service_not_active(err: &windows_service::Error) -> bool {
    match err {
        windows_service::Error::Winapi(io_err) => io_err.raw_os_error() == Some(1062),
        _ => {
            let text = format!("{err} {err:?}").to_lowercase();
            text.contains("1062") || text.contains("not active") || text.contains("not_active")
        }
    }
}

#[cfg(windows)]
fn remove_tray_autostart_entries() {
    let mut paths = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        paths.push(
            PathBuf::from(appdata)
                .join(r"Microsoft\Windows\Start Menu\Programs\Startup\pc-guard-tray.lnk"),
        );
    }
    paths.push(
        program_data_dir()
            .join(r"Microsoft\Windows\Start Menu\Programs\Startup\pc-guard-tray.lnk"),
    );

    for path in paths {
        match fs::remove_file(&path) {
            Ok(()) => println!("Atalho de autostart removido: {}", path.display()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => eprintln!(
                "aviso: não foi possível remover o atalho '{}': {err}",
                path.display()
            ),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_path_uses_programdata_env_and_windows_fallback() {
        let previous = std::env::var_os("PROGRAMDATA");
        let temp = tempfile::tempdir().expect("tempdir");
        let custom = temp.path().join("ProgramDataCustom");

        std::env::set_var("PROGRAMDATA", &custom);
        assert_eq!(
            default_config_path(),
            custom.join("pc-guard").join("config.toml")
        );

        std::env::remove_var("PROGRAMDATA");
        let expected_fallback = PathBuf::from(r"C:\ProgramData")
            .join("pc-guard")
            .join("config.toml");
        assert_eq!(default_config_path(), expected_fallback);

        std::env::set_var("PROGRAMDATA", "");
        assert_eq!(default_config_path(), expected_fallback);

        match previous {
            Some(value) => std::env::set_var("PROGRAMDATA", value),
            None => std::env::remove_var("PROGRAMDATA"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn absolutize_service_binary_resolves_and_strips_verbatim_prefix() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("pc-guard-daemon.exe");
        fs::write(&exe, b"stub").expect("escrever stub");

        let resolved = absolutize_service_binary(&exe).expect("resolver executável");
        assert!(resolved.is_absolute());
        assert!(
            !resolved.to_string_lossy().starts_with(r"\\?"),
            "prefixo verbatim não removido: {}",
            resolved.display()
        );
        assert_eq!(
            resolved.file_name().and_then(|name| name.to_str()),
            Some("pc-guard-daemon.exe")
        );

        let missing = dir.path().join("missing.exe");
        let err = absolutize_service_binary(&missing).expect_err("executável ausente deve falhar");
        assert!(err.to_string().contains("não encontrado"), "{err}");
    }

    #[cfg(windows)]
    #[test]
    fn strip_windows_verbatim_prefix_handles_regular_and_unc_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(
                r"\\?\C:\ProgramData\pc-guard\pc-guard-daemon.exe"
            )),
            PathBuf::from(r"C:\ProgramData\pc-guard\pc-guard-daemon.exe")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(
                r"\\?\UNC\server\share\pc-guard-daemon.exe"
            )),
            PathBuf::from(r"\\server\share\pc-guard-daemon.exe")
        );
    }
}
