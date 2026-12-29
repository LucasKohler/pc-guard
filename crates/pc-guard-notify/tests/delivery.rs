mod common;

use std::time::Duration;

use common::{
    notifier_for, test_alert, test_settings, TestReply, TestResponse, TestTelegramServer,
};
use pc_guard_core::ports::AlertSink;
use pc_guard_notify::{SendOutcome, TelegramCredentials, TelegramNotifier};

const TOKEN: &str = "123456:SECRET_TOKEN_DELIVERY";
const CHAT_ID: &str = "998877";

#[test]
fn sends_alert_successfully_to_telegram_api() {
    let server = TestTelegramServer::start(|_, _| TestReply::Respond(TestResponse::ok()));
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        2,
        Duration::from_millis(5),
    );
    let alert = test_alert("Queda de energia", "Reinício inesperado detectado");

    let result = notifier.send(&alert);

    assert!(result.is_ok(), "envio deveria ter sucesso: {result:?}");
    let requests = server.requests();
    assert_eq!(requests.len(), 1, "deveria existir uma única requisição");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(
        requests[0].path,
        format!("/bot{TOKEN}/sendMessage"),
        "endpoint do Telegram incorreto"
    );
    let payload = requests[0].json_body();
    assert_eq!(payload["chat_id"], CHAT_ID);
    let text = payload["text"].as_str().expect("texto da mensagem");
    assert!(
        text.contains("Queda de energia"),
        "texto sem título: {text}"
    );
    assert!(
        text.contains("Reinício inesperado detectado"),
        "texto sem mensagem: {text}"
    );
    assert!(
        !queue_path.exists(),
        "alerta entregue não deveria criar fila offline"
    );
}

#[test]
fn send_alert_reports_sent_outcome() {
    let server = TestTelegramServer::start(|_, _| TestReply::Respond(TestResponse::ok()));
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let settings = test_settings(&server.url(), &queue_path, 0, Duration::ZERO);
    let notifier =
        TelegramNotifier::new(TelegramCredentials::new(TOKEN, CHAT_ID), settings).unwrap();

    let outcome = notifier
        .send_alert(&test_alert("Título", "Mensagem"))
        .expect("envio direto");

    assert_eq!(outcome, SendOutcome::Sent);
}
