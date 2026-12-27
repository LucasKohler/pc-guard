#![cfg(windows)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{
    connect_named_pipe, current_user_pipe_sddl, read_ndjson, serve_pipe_listener, write_ndjson,
    write_raw_line, FnHandler, NamedPipeListener,
};
use serde_json::json;
use tokio::io::BufReader;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_pipe_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!(
        r"\\.\pipe\pc-guard-test-{}-{}-{}",
        std::process::id(),
        nanos,
        n
    )
}

#[tokio::test]
async fn named_pipe_roundtrip_and_malformed_keep_server_alive() {
    let pipe_name = unique_pipe_name();
    let listener = NamedPipeListener::bind(&pipe_name).expect("criar named pipe");
    let handler = FnHandler::new(|request: IpcRequest| {
        let payload = match &request.command {
            IpcCommand::GetStatus => Some(json!({"status": "running"})),
            _ => None,
        };
        std::future::ready(IpcResponse::success(&request, payload))
    });

    let server = tokio::spawn(async move {
        serve_pipe_listener(listener, Arc::new(handler)).await
    });

    let conn = tokio::time::timeout(Duration::from_secs(5), connect_named_pipe(&pipe_name))
        .await
        .expect("timeout conectando")
        .expect("conectar ao named pipe");

    let (read_half, mut write_half) = tokio::io::split(conn);
    let mut reader = BufReader::new(read_half);

    write_ndjson(
        &mut write_half,
        &IpcRequest::new("pipe-1", IpcCommand::GetStatus),
    )
    .await
    .expect("escrever pedido");
    let response: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("resposta");
    assert!(response.ok);
    assert_eq!(response.id, "pipe-1");
    assert_eq!(response.payload, Some(json!({"status": "running"})));

    write_raw_line(&mut write_half, "isto não é json")
        .await
        .expect("escrever malformado");
    let invalid: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("resposta de erro");
    assert!(!invalid.ok);
    assert!(invalid.error.is_some());

    write_ndjson(
        &mut write_half,
        &IpcRequest::new("pipe-2", IpcCommand::GetStatus),
    )
    .await
    .expect("escrever segundo pedido");
    let second: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("resposta");
    assert!(second.ok);
    assert_eq!(second.id, "pipe-2");

    drop(write_half);
    drop(reader);
    server.abort();
}

#[test]
fn pipe_security_descriptor_is_restricted_to_system_admins_and_user() {
    let sddl = current_user_pipe_sddl().expect("gerar SDDL");
    assert!(sddl.starts_with("D:P"), "sddl inesperado: {sddl}");
    assert_eq!(
        sddl.matches("(A;;").count(),
        3,
        "deve ter exatamente SYSTEM, Administrators e usuário: {sddl}"
    );
    assert!(sddl.contains(";;;SY)"), "sem SYSTEM: {sddl}");
    assert!(sddl.contains(";;;BA)"), "sem Administrators: {sddl}");
    assert!(!sddl.contains(";;;WD)"), "não deve liberar Everyone: {sddl}");
    assert!(!sddl.contains(";;;AU)"), "não deve liberar Authenticated Users: {sddl}");
    assert!(
        sddl.contains(";;;S-1-"),
        "deve conter SID do usuário atual: {sddl}"
    );
}
