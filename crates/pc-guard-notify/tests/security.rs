mod common;

use std::time::Duration;

use common::{
    notifier_for, test_alert, LogBuffer, TestReply, TestResponse, TestTelegramServer,
};
use pc_guard_core::ports::AlertSink;

const SECRET_TOKEN: &str = "987654:SECRET_TOKEN_NAO_PODE_VAZAR_XYZ";

fn assert_auth_error_redacts_token(status: u16, description: &str) {
    let body = format!(r#"{{"ok":false,"description":"{description}"}}"#);
    let server = TestTelegramServer::start(move |_, _| {
        TestReply::Respond(TestResponse::json(status, &body))
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        SECRET_TOKEN,
        "424242",
        2,
        Duration::ZERO,
    );

    let logs = LogBuffer::new();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(logs.writer())
        .finish();
    let result = tracing::subscriber::with_default(subscriber, || {
        notifier.send(&test_alert("Alerta", "Falha de autenticação"))
    });

    let error = result.expect_err("401/403 deve retornar erro permanente");
    let rendered_error = format!("{error} {error:?}");
    assert!(
        !rendered_error.contains(SECRET_TOKEN),
        "erro vazou token: {rendered_error}"
    );
    assert!(
        !rendered_error.contains("bot987654"),
        "erro vazou URL com token: {rendered_error}"
    );

    let log_text = logs.contents();
    assert!(
        !log_text.is_empty(),
        "falha de autenticação deveria ser logada"
    );
    assert!(
        !log_text.contains(SECRET_TOKEN),
        "log vazou token: {log_text}"
    );
    assert!(
        log_text.contains(&status.to_string()),
        "log deveria citar o status HTTP {status}: {log_text}"
    );
    assert!(
        !log_text.contains(description),
        "log não deve despejar corpo da resposta: {log_text}"
    );

    let requests = server.requests();
    assert_eq!(
        requests.len(),
        1,
        "falha de autenticação não deveria repetir mesmo com retries disponíveis"
    );
    assert!(
        requests[0].path.contains(SECRET_TOKEN),
        "token deveria ser usado no caminho da API, não no log"
    );
    assert!(
        !queue_path.exists(),
        "falha de autenticação não deve enfileirar para retry infinito"
    );
}

#[test]
fn http_401_does_not_leak_token_in_logs_or_error() {
    assert_auth_error_redacts_token(401, "Unauthorized");
}

#[test]
fn http_403_does_not_leak_token_in_logs_or_error() {
    assert_auth_error_redacts_token(403, "Forbidden");
}
