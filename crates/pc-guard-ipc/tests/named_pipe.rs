#![cfg(windows)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{
    connect_named_pipe, current_user_pipe_sddl, pipe_sddl, pipe_sddl_for_sids, read_ndjson,
    serve_pipe_listener, write_ndjson, write_raw_line, FnHandler, NamedPipeListener,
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

fn current_user_sid_from_sddl() -> String {
    let sddl = current_user_pipe_sddl().expect("gerar SDDL do usuário atual");
    sddl.split("(A;;GA;;;")
        .filter_map(|part| part.strip_suffix(')'))
        .find(|principal| principal.starts_with("S-1-5-"))
        .expect("SDDL sem SID individual do usuário atual")
        .to_string()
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

    let server =
        tokio::spawn(async move { serve_pipe_listener(listener, Arc::new(handler)).await });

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
    assert!(
        !sddl.contains(";;;WD)"),
        "não deve liberar Everyone: {sddl}"
    );
    assert!(
        !sddl.contains(";;;AU)"),
        "não deve liberar Authenticated Users: {sddl}"
    );
    assert!(
        !sddl.contains(";;;AN)"),
        "não deve liberar Anonymous: {sddl}"
    );
    assert!(
        sddl.contains(";;;S-1-"),
        "deve conter SID do usuário atual: {sddl}"
    );
}

#[test]
fn pipe_sddl_with_explicit_user_sid_while_service_is_system_does_not_duplicate_sy() {
    let user_sid = "S-1-5-21-1111111111-2222222222-3333333333-1001";
    let sddl =
        pipe_sddl_for_sids("S-1-5-18", Some(user_sid)).expect("gerar SDDL com SID explícito");

    assert!(sddl.starts_with("D:P"), "sddl inesperado: {sddl}");
    assert_eq!(
        sddl.matches("(A;;").count(),
        3,
        "deve ter SYSTEM, Administrators e usuário explícito: {sddl}"
    );
    assert_eq!(sddl.matches(";;;SY)").count(), 1, "SY duplicado: {sddl}");
    assert_eq!(sddl.matches(";;;BA)").count(), 1, "BA duplicado: {sddl}");
    assert_eq!(
        sddl.matches(&format!(";;;{user_sid})")).count(),
        1,
        "SID do usuário ausente ou duplicado: {sddl}"
    );
    assert!(
        !sddl.contains(";;;WD)"),
        "não deve incluir Everyone: {sddl}"
    );
    assert!(
        !sddl.contains(";;;AN)"),
        "não deve incluir Anonymous: {sddl}"
    );

    let current_sid = current_user_sid_from_sddl();
    let direct = pipe_sddl(Some(&current_sid)).expect("pipe_sddl com usuário explícito");
    assert!(direct.contains(&format!(";;;{current_sid})")), "{direct}");
    assert_eq!(direct.matches(";;;SY)").count(), 1, "{direct}");
    assert!(!direct.contains(";;;WD)"));
    assert!(!direct.contains(";;;AN)"));
}

#[test]
fn pipe_sddl_deduplicates_system_current_sid_and_rejects_invalid_or_public_sids() {
    let system_only = pipe_sddl_for_sids("S-1-5-18", None).expect("SDDL do SYSTEM");
    assert_eq!(system_only.matches("(A;;").count(), 2, "{system_only}");
    assert_eq!(system_only.matches(";;;SY)").count(), 1, "{system_only}");
    assert_eq!(system_only.matches(";;;BA)").count(), 1, "{system_only}");

    for bad in [
        "WD",
        "AN",
        "S-1-1-0",
        "S-1-5-7",
        "S-1-5-11",
        "S-1-5-32-545",
        "S-1-5-32-544",
        "S-1-5-18",
        "S-1-5-abc",
        "S-1-5-21-1-2-3",
        "S-1-5-21-1-2-3-4-5",
        "S-1-5-21-1-2-3-abc",
        "not-a-sid",
    ] {
        assert!(
            pipe_sddl(Some(bad)).is_err(),
            "SID inválido/grupo/amplo deveria ser rejeitado como allowed_user_sid: {bad}"
        );
    }

    let valid_user = "S-1-5-21-1111111111-2222222222-3333333333-1001";
    let current_individual = pipe_sddl_for_sids(valid_user, None)
        .expect("current_sid individual deve ser aceito quando allowed_user_sid é None");
    assert!(
        current_individual.contains(&format!(";;;{valid_user})")),
        "{current_individual}"
    );
    assert_eq!(current_individual.matches(";;;SY)").count(), 1);

    assert!(
        pipe_sddl_for_sids("S-1-5-18", None).is_ok(),
        "current_sid LocalSystem deve ser aceito com allowed_user_sid None"
    );
    assert!(
        pipe_sddl_for_sids("S-1-5-11", None).is_err(),
        "current_sid de grupo amplo deve ser rejeitado"
    );
    assert!(
        pipe_sddl_for_sids("S-1-5-32-545", None).is_err(),
        "current_sid de grupo Users deve ser rejeitado"
    );

    let pipe_name = unique_pipe_name();
    assert!(
        NamedPipeListener::bind_with_allowed_user(&pipe_name, Some("WD")).is_err(),
        "listener deve validar o SID autorizado"
    );
}

#[test]
fn pipe_sddl_rejects_domain_users_group_sid_in_both_layers() {
    let builtin_admin = "S-1-5-21-1000-2000-3000-500";
    let admin_sddl = pipe_sddl_for_sids(builtin_admin, None)
        .expect("Administrador interno (RID 500) deve ser aceito como current_sid");
    assert!(
        admin_sddl.contains(&format!(";;;{builtin_admin})")),
        "{admin_sddl}"
    );

    let domain_users = "S-1-5-21-1000-2000-3000-513";

    assert!(
        pipe_sddl_for_sids("S-1-5-18", Some(domain_users)).is_err(),
        "pipe_sddl_for_sids deve rejeitar RID de grupo bem conhecido (Domain Users 513)"
    );
    assert!(
        pipe_sddl_for_sids(domain_users, None).is_err(),
        "current_sid com RID de grupo também deve ser rejeitado"
    );
    assert!(
        pipe_sddl(Some(domain_users)).is_err(),
        "pipe_sddl deve rejeitar Domain Users pelo RID antes do lookup Win32"
    );
}

#[test]
fn pipe_sddl_runtime_accepts_current_user_and_rejects_nonexistent_sid() {
    let current_sid = current_user_sid_from_sddl();
    let sddl = pipe_sddl(Some(&current_sid)).expect("SID do usuário atual deve ser aceito");
    assert!(
        sddl.contains(&format!(";;;{current_sid})")),
        "SDDL sem SID do usuário atual: {sddl}"
    );
    assert!(sddl.starts_with("D:P"), "sddl inesperado: {sddl}");
    assert_eq!(sddl.matches("(A;;").count(), 3, "{sddl}");

    assert!(
        pipe_sddl(Some("S-1-5-21-1-2-3-1001")).is_err(),
        "SID existente no formato mas sem conta deve ser rejeitado pelo lookup Win32"
    );
}
