#![allow(dead_code)]

use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

use pc_guard_core::ports::Alert;
use pc_guard_notify::{NotifierSettings, TelegramNotifier};

#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub body: String,
}

impl RecordedRequest {
    pub fn json_body(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("corpo da requisição deveria ser JSON")
    }
}

#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: u16,
    pub body: String,
}

impl TestResponse {
    pub fn ok() -> Self {
        Self {
            status: 200,
            body: r#"{"ok":true,"result":{"message_id":1}}"#.to_string(),
        }
    }

    pub fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum TestReply {
    Respond(TestResponse),
    DropConnection,
}

pub struct TestTelegramServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    shutdown: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl TestTelegramServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest, usize) -> TestReply + Send + Sync + 'static,
    {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (addr_tx, addr_rx) = mpsc::channel();

        let thread_requests = requests.clone();
        let thread_shutdown = shutdown.clone();
        let handler = Arc::new(handler);

        let thread = thread::Builder::new()
            .name("test-telegram-server".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("runtime de teste");
                runtime.block_on(async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                        .await
                        .expect("bind do servidor de teste");
                    let addr = listener.local_addr().expect("endereço local");
                    addr_tx.send(addr).expect("enviar endereço do servidor");

                    loop {
                        if thread_shutdown.load(Ordering::SeqCst) {
                            break;
                        }
                        let accepted = tokio::time::timeout(
                            Duration::from_millis(50),
                            listener.accept(),
                        )
                        .await;
                        let Ok(Ok((mut stream, _peer))) = accepted else {
                            continue;
                        };
                        if thread_shutdown.load(Ordering::SeqCst) {
                            break;
                        }

                        let Some(request) = read_request(&mut stream).await else {
                            continue;
                        };
                        let index = {
                            let mut recorded = thread_requests.lock().unwrap();
                            let index = recorded.len();
                            recorded.push(request.clone());
                            index
                        };
                        let reply = handler(&request, index);
                        match reply {
                            TestReply::DropConnection => {
                                drop(stream);
                            }
                            TestReply::Respond(response) => {
                                write_response(&mut stream, &response).await;
                            }
                        }
                    }
                });
            })
            .expect("spawn do servidor de teste");

        let addr = addr_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("servidor de teste não subiu");

        Self {
            addr,
            requests,
            shutdown,
            thread: Some(thread),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for TestTelegramServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect_timeout(&self.addr, Duration::from_millis(50));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<RecordedRequest> {
    use tokio::io::AsyncReadExt;

    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = find_subsequence(&buffer, b"\r\n\r\n") {
            break position;
        }
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return None,
            Ok(Ok(read)) => buffer.extend_from_slice(&chunk[..read]),
        }
    };

    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }

    let body_start = header_end + 4;
    while buffer.len() < body_start + content_length {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(read)) => buffer.extend_from_slice(&chunk[..read]),
        }
    }
    let body_end = (body_start + content_length).min(buffer.len());
    let body = String::from_utf8_lossy(&buffer[body_start..body_end]).to_string();

    Some(RecordedRequest { method, path, body })
}

async fn write_response(stream: &mut tokio::net::TcpStream, response: &TestResponse) {
    use tokio::io::AsyncWriteExt;

    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        reason,
        response.body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(response.body.as_bytes()).await;
    let _ = stream.flush().await;
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub fn test_settings(
    server_url: &str,
    queue_path: &Path,
    max_retries: u32,
    base_backoff: Duration,
) -> NotifierSettings {
    NotifierSettings {
        api_base_url: server_url.to_string(),
        queue_path: queue_path.to_path_buf(),
        max_retries,
        base_backoff,
        request_timeout: Duration::from_secs(5),
    }
}

pub fn test_alert(title: &str, message: &str) -> Alert {
    Alert {
        title: title.to_string(),
        message: message.to_string(),
    }
}

#[derive(Clone)]
pub struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }

    pub fn contents(&self) -> String {
        let bytes = self.0.lock().unwrap().clone();
        String::from_utf8_lossy(&bytes).to_string()
    }

    pub fn writer(&self) -> LogWriter {
        LogWriter(self.0.clone())
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = SharedWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SharedWriter(self.0.clone())
    }
}

pub struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn notifier_for(
    server_url: &str,
    queue_path: &Path,
    token: &str,
    chat_id: &str,
    max_retries: u32,
    base_backoff: Duration,
) -> TelegramNotifier {
    // Mantém os callsites de tracing habilitados mesmo em testes paralelos que
    // não instalam um subscriber com escopo.
    static GLOBAL_TRACING: Once = Once::new();
    GLOBAL_TRACING.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::io::sink)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
    let settings = test_settings(server_url, queue_path, max_retries, base_backoff);
    TelegramNotifier::new(
        pc_guard_notify::TelegramCredentials::new(token, chat_id),
        settings,
    )
    .expect("notifier de teste")
}
