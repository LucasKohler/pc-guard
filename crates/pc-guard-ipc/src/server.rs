use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use pc_guard_core::protocol::{IpcRequest, IpcResponse, IPC_VERSION};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, BufReader, ReadHalf, WriteHalf};

use crate::error::IpcError;
use crate::transport::{read_raw_line, write_ndjson};

pub trait RequestHandler: Send + Sync {
    fn handle(&self, request: IpcRequest)
        -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>>;
}

pub struct FnHandler<F>(F);

impl<F> FnHandler<F> {
    pub fn new(handler: F) -> Self {
        Self(handler)
    }
}

impl<F> Clone for FnHandler<F>
where
    F: Clone,
{
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<F, Fut> RequestHandler for FnHandler<F>
where
    F: Fn(IpcRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = IpcResponse> + Send + 'static,
{
    fn handle(
        &self,
        request: IpcRequest,
    ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>> {
        Box::pin((self.0)(request))
    }
}

impl<H> RequestHandler for Arc<H>
where
    H: RequestHandler + ?Sized,
{
    fn handle(
        &self,
        request: IpcRequest,
    ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + '_>> {
        (**self).handle(request)
    }
}

pub async fn serve_connection<S, H>(stream: S, handler: H) -> Result<(), IpcError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
    H: RequestHandler,
{
    let (read_half, mut writer): (ReadHalf<S>, WriteHalf<S>) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    loop {
        let line = match read_raw_line(&mut reader).await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(IpcError::InvalidUtf8(msg)) => {
                let response = IpcResponse {
                    version: IPC_VERSION,
                    id: String::new(),
                    ok: false,
                    payload: None,
                    error: Some(format!("UTF-8 inválido na requisição: {msg}")),
                };
                write_ndjson(&mut writer, &response).await?;
                continue;
            }
            Err(err) => return Err(err),
        };

        if line.trim().is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<IpcRequest>(&line) {
            Ok(request) => {
                if request.version != IPC_VERSION {
                    IpcResponse::error(
                        &request,
                        format!("versão IPC não suportada: {}", request.version),
                    )
                } else {
                    handler.handle(request).await
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "requisição IPC inválida");
                let (id, version) = extract_envelope(&line);
                IpcResponse {
                    version,
                    id,
                    ok: false,
                    payload: None,
                    error: Some(format!("requisição inválida: {err}")),
                }
            }
        };

        write_ndjson(&mut writer, &response).await?;
    }

    Ok(())
}

fn extract_envelope(line: &str) -> (String, u8) {
    match serde_json::from_str::<Value>(line) {
        Ok(value) => {
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let version = value
                .get("version")
                .and_then(Value::as_u64)
                .and_then(|v| u8::try_from(v).ok())
                .unwrap_or(IPC_VERSION);
            (id, version)
        }
        Err(_) => (String::new(), IPC_VERSION),
    }
}
