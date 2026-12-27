use pc_guard_core::protocol::{IpcRequest, IpcResponse};
use tokio::io::{AsyncRead, AsyncWrite, BufReader, ReadHalf, WriteHalf};

use crate::error::IpcError;
use crate::transport::{read_ndjson, write_ndjson};

pub struct IpcClient<S> {
    reader: BufReader<ReadHalf<S>>,
    writer: WriteHalf<S>,
}

impl<S> IpcClient<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    pub fn new(stream: S) -> Self {
        let (read_half, write_half) = tokio::io::split(stream);
        Self {
            reader: BufReader::new(read_half),
            writer: write_half,
        }
    }

    pub async fn request(&mut self, request: IpcRequest) -> Result<IpcResponse, IpcError> {
        write_ndjson(&mut self.writer, &request).await?;
        match read_ndjson::<_, IpcResponse>(&mut self.reader).await? {
            Some(response) => {
                if response.id != request.id {
                    return Err(IpcError::IdMismatch {
                        expected: request.id,
                        actual: response.id,
                    });
                }
                Ok(response)
            }
            None => Err(IpcError::Protocol(
                "conexão encerrada antes da resposta".to_string(),
            )),
        }
    }
}
