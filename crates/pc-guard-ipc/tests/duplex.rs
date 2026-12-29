use std::time::Duration;

use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{
    read_ndjson, serve_connection, write_ndjson, write_raw_line, FnHandler, IpcClient, IpcError,
};
use serde_json::json;
use tokio::io::{AsyncWriteExt, BufReader};

fn handler(
) -> FnHandler<impl Fn(IpcRequest) -> std::future::Ready<IpcResponse> + Send + Sync + 'static> {
    FnHandler::new(|request: IpcRequest| {
        let payload = match &request.command {
            IpcCommand::GetStatus => Some(json!({"status": "ok"})),
            IpcCommand::ListProfiles => Some(json!({"profiles": ["trabalho", "jogo"]})),
            IpcCommand::ApplyProfile { name, dry_run, .. } => {
                Some(json!({"profile": name, "dry_run": dry_run}))
            }
            _ => None,
        };
        std::future::ready(IpcResponse::success(&request, payload))
    })
}

#[tokio::test]
async fn roundtrip_ndjson_over_duplex() {
    let (client_io, server_io) = tokio::io::duplex(8192);
    let server = tokio::spawn(async move { serve_connection(server_io, handler()).await });

    let mut client = IpcClient::new(client_io);

    let first = tokio::time::timeout(
        Duration::from_secs(5),
        client.request(IpcRequest::new("1", IpcCommand::GetStatus)),
    )
    .await
    .expect("timeout")
    .expect("resposta");
    assert!(first.ok);
    assert_eq!(first.id, "1");
    assert_eq!(first.payload, Some(json!({"status": "ok"})));

    let second = tokio::time::timeout(
        Duration::from_secs(5),
        client.request(IpcRequest::new(
            "2",
            IpcCommand::ApplyProfile {
                name: "jogo".to_string(),
                dry_run: true,
                force: false,
            },
        )),
    )
    .await
    .expect("timeout")
    .expect("resposta");
    assert!(second.ok);
    assert_eq!(
        second.payload,
        Some(json!({"profile": "jogo", "dry_run": true}))
    );

    drop(client);
    let server_result = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("timeout servidor")
        .expect("join");
    assert!(server_result.is_ok());
}

#[tokio::test]
async fn malformed_json_and_unknown_command_do_not_kill_server() {
    let (client_io, server_io) = tokio::io::duplex(16384);
    let server = tokio::spawn(async move { serve_connection(server_io, handler()).await });

    let (read_half, mut write_half) = tokio::io::split(client_io);
    let mut reader = BufReader::new(read_half);

    // JSON malformado: o servidor responde erro e continua atendendo.
    write_raw_line(&mut write_half, "{isto não é json")
        .await
        .expect("escrever linha inválida");
    let invalid: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("deve haver resposta");
    assert!(!invalid.ok);
    assert!(invalid.error.is_some());
    assert_eq!(invalid.id, "");

    // Comando desconhecido: preserva id/versão e responde erro.
    write_raw_line(
        &mut write_half,
        r#"{"version":1,"id":"bad-cmd","command":{"type":"explodir"}}"#,
    )
    .await
    .expect("escrever comando desconhecido");
    let unknown: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("deve haver resposta");
    assert!(!unknown.ok);
    assert_eq!(unknown.id, "bad-cmd");
    assert_eq!(unknown.version, 1);
    assert!(unknown.error.is_some());

    // O servidor continua vivo para o próximo pedido válido.
    let valid = IpcRequest::new("ok-1", IpcCommand::ListProfiles);
    write_ndjson(&mut write_half, &valid)
        .await
        .expect("escrever válido");
    let response: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("deve haver resposta");
    assert!(response.ok);
    assert_eq!(response.id, "ok-1");
    assert_eq!(
        response.payload,
        Some(json!({"profiles": ["trabalho", "jogo"]}))
    );

    drop(write_half);
    drop(reader);
    let server_result = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("timeout servidor")
        .expect("join");
    assert!(server_result.is_ok());
}

#[tokio::test]
async fn client_rejects_response_with_mismatched_id() {
    let (client_io, server_io) = tokio::io::duplex(4096);
    let server = tokio::spawn(async move {
        serve_connection(
            server_io,
            FnHandler::new(|request: IpcRequest| {
                std::future::ready(IpcResponse {
                    version: request.version,
                    id: "id-errado".to_string(),
                    ok: true,
                    payload: None,
                    error: None,
                })
            }),
        )
        .await
    });

    let mut client = IpcClient::new(client_io);
    let err = tokio::time::timeout(
        Duration::from_secs(5),
        client.request(IpcRequest::new("esperado", IpcCommand::GetStatus)),
    )
    .await
    .expect("timeout")
    .expect_err("id divergente deve retornar erro");

    match err {
        IpcError::IdMismatch { expected, actual } => {
            assert_eq!(expected, "esperado");
            assert_eq!(actual, "id-errado");
        }
        other => panic!("erro inesperado: {other:?}"),
    }

    // Após um IdMismatch a conexão está dessincronizada: a próxima chamada
    // deve falhar imediatamente sem consumir outra resposta do stream.
    let second = tokio::time::timeout(
        Duration::from_secs(5),
        client.request(IpcRequest::new("segunda", IpcCommand::GetStatus)),
    )
    .await
    .expect("timeout");
    assert!(
        matches!(second, Err(IpcError::Protocol(_))),
        "segunda chamada deveria falhar com Protocol: {second:?}"
    );

    drop(client);
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
}

#[tokio::test]
async fn invalid_utf8_returns_structured_error_and_keeps_connection_alive() {
    let (client_io, server_io) = tokio::io::duplex(16384);
    let server = tokio::spawn(async move { serve_connection(server_io, handler()).await });

    let (read_half, mut write_half) = tokio::io::split(client_io);
    let mut reader = BufReader::new(read_half);

    let mut raw = Vec::new();
    raw.extend_from_slice(
        br#"{"version":1,"id":"1","command":{"type":"send_test_alert","message":""#,
    );
    raw.extend_from_slice(&[0xFF, 0xFE]);
    raw.extend_from_slice(br#""}}"#);
    raw.push(b'\n');
    write_half
        .write_all(&raw)
        .await
        .expect("escrever UTF-8 inválido");
    write_half.flush().await.expect("flush");

    let error_response: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("servidor deve responder erro estruturado");
    assert!(!error_response.ok);
    assert_eq!(error_response.version, 1);
    assert_eq!(error_response.id, "");
    assert!(error_response.payload.is_none());
    assert!(
        error_response
            .error
            .as_deref()
            .is_some_and(|err| err.contains("UTF-8")),
        "erro inesperado: {:?}",
        error_response.error
    );

    let valid = IpcRequest::new("depois-do-erro", IpcCommand::GetStatus);
    write_ndjson(&mut write_half, &valid)
        .await
        .expect("escrever request válido");
    let ok_response: IpcResponse = tokio::time::timeout(
        Duration::from_secs(5),
        read_ndjson::<_, IpcResponse>(&mut reader),
    )
    .await
    .expect("timeout")
    .expect("leitura")
    .expect("servidor deve continuar atendendo");
    assert!(ok_response.ok);
    assert_eq!(ok_response.id, "depois-do-erro");
    assert_eq!(ok_response.payload, Some(json!({"status": "ok"})));

    drop(write_half);
    drop(reader);
    let server_result = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("timeout servidor")
        .expect("join");
    assert!(server_result.is_ok());
}
