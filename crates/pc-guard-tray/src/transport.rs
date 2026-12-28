use std::time::Duration;

use pc_guard_core::protocol::{IpcRequest, IpcResponse};
use pc_guard_ipc::{connect_named_pipe, IpcClient, DEFAULT_PIPE_NAME};
use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::runtime::Runtime;

const IPC_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    message: String,
}

impl TransportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TransportError {}

pub trait IpcTransport {
    fn send(&mut self, request: IpcRequest) -> Result<IpcResponse, TransportError>;
}

/// Transporte real sobre o named pipe do daemon. Reconecta sob demanda:
/// uma falha descarta o cliente atual e a próxima chamada tenta conectar de novo.
pub struct PipeTransport {
    runtime: Runtime,
    pipe_name: String,
    client: Option<IpcClient<NamedPipeClient>>,
}

impl PipeTransport {
    pub fn connect_default() -> Result<Self, TransportError> {
        Self::new(DEFAULT_PIPE_NAME)
    }

    pub fn new(pipe_name: impl Into<String>) -> Result<Self, TransportError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| TransportError::new(format!("falha ao criar runtime IPC: {err}")))?;
        Ok(Self {
            runtime,
            pipe_name: pipe_name.into(),
            client: None,
        })
    }
}

impl IpcTransport for PipeTransport {
    fn send(&mut self, request: IpcRequest) -> Result<IpcResponse, TransportError> {
        let Self {
            runtime,
            pipe_name,
            client,
        } = self;

        if client.is_none() {
            let name = pipe_name.clone();
            let connected = runtime.block_on(async move {
                tokio::time::timeout(IPC_TIMEOUT, connect_named_pipe(&name)).await
            });
            match connected {
                Ok(Ok(stream)) => *client = Some(IpcClient::new(stream)),
                Ok(Err(err)) => return Err(TransportError::new(err.to_string())),
                Err(_) => {
                    return Err(TransportError::new(
                        "timeout ao conectar no named pipe do pc-guard",
                    ))
                }
            }
        }

        let timeout = match &request.command {
            pc_guard_core::protocol::IpcCommand::ApplyProfile { dry_run, .. } if !*dry_run => {
                Duration::from_secs(600)
            }
            pc_guard_core::protocol::IpcCommand::EnsureLogin
            | pc_guard_core::protocol::IpcCommand::GetGameWarnings => Duration::from_secs(600),
            _ => IPC_TIMEOUT,
        };
        let result = {
            let connected = client.as_mut().expect("cliente IPC conectado");
            runtime.block_on(async {
                tokio::time::timeout(timeout, connected.request(request)).await
            })
        };

        match result {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(err)) => {
                *client = None;
                Err(TransportError::new(err.to_string()))
            }
            Err(_) => {
                *client = None;
                Err(TransportError::new("timeout na requisição IPC"))
            }
        }
    }
}
