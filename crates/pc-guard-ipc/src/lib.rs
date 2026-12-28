pub mod client;
pub mod error;
pub mod pipe;
pub mod server;
pub mod transport;

pub use client::IpcClient;
pub use error::IpcError;
pub use pipe::*;
pub use server::{serve_connection, FnHandler, RequestHandler};
pub use transport::{
    read_ndjson, read_ndjson_with_limit, read_raw_line, read_raw_line_with_limit, write_ndjson,
    write_raw_line, MAX_FRAME_BYTES,
};
