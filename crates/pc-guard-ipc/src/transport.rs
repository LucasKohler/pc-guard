use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::IpcError;

pub async fn write_ndjson<W, T>(writer: &mut W, value: &T) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
    T: Serialize + ?Sized,
{
    let line = serde_json::to_string(value)?;
    write_raw_line(writer, &line).await
}

pub async fn write_raw_line<W>(writer: &mut W, line: &str) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
{
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_raw_line<R>(reader: &mut R) -> Result<Option<String>, IpcError>
where
    R: AsyncBufRead + Unpin,
{
    let mut bytes = Vec::new();
    let read = reader.read_until(b'\n', &mut bytes).await?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.ends_with(b"\n") {
        bytes.pop();
        if bytes.ends_with(b"\r") {
            bytes.pop();
        }
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

pub async fn read_ndjson<R, T>(reader: &mut R) -> Result<Option<T>, IpcError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    loop {
        let Some(line) = read_raw_line(reader).await? else {
            return Ok(None);
        };
        if line.trim().is_empty() {
            continue;
        }
        let decoded = serde_json::from_str::<T>(&line)?;
        return Ok(Some(decoded));
    }
}
