use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::IpcError;

pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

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
    read_raw_line_with_limit(reader, MAX_FRAME_BYTES).await
}

pub async fn read_raw_line_with_limit<R>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, IpcError>
where
    R: AsyncBufRead + Unpin,
{
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }

        let newline = available.iter().position(|&b| b == b'\n');
        let chunk_len = newline.unwrap_or(available.len());
        if bytes.len().saturating_add(chunk_len) > max_bytes {
            return Err(IpcError::FrameTooLarge { limit: max_bytes });
        }
        bytes.extend_from_slice(&available[..chunk_len]);
        let consume_len = if newline.is_some() {
            chunk_len + 1
        } else {
            chunk_len
        };
        reader.consume(consume_len);
        if newline.is_some() {
            break;
        }
    }

    if bytes.ends_with(b"\r") {
        bytes.pop();
    }
    let line = std::str::from_utf8(&bytes).map_err(|err| IpcError::InvalidUtf8(err.to_string()))?;
    Ok(Some(line.to_owned()))
}

pub async fn read_ndjson<R, T>(reader: &mut R) -> Result<Option<T>, IpcError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    read_ndjson_with_limit(reader, MAX_FRAME_BYTES).await
}

pub async fn read_ndjson_with_limit<R, T>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<T>, IpcError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    loop {
        let Some(line) = read_raw_line_with_limit(reader, max_bytes).await? else {
            return Ok(None);
        };
        if line.trim().is_empty() {
            continue;
        }
        let decoded = serde_json::from_str::<T>(&line)?;
        return Ok(Some(decoded));
    }
}
