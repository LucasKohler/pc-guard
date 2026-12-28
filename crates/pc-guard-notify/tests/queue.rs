mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    notifier_for, test_alert, TestReply, TestResponse, TestTelegramServer,
};
use pc_guard_notify::{DrainReport, SendOutcome};

const TOKEN: &str = "555555:QUEUE_TOKEN";
const CHAT_ID: &str = "777";

fn persisted_queue(queue_path: &std::path::Path) -> serde_json::Value {
    let raw = std::fs::read_to_string(queue_path).expect("alerta-queue.json deveria existir");
    serde_json::from_str(&raw).expect("alerta-queue.json deveria conter JSON válido")
}

fn assert_no_temp_files(dir: &std::path::Path) {
    let leftovers: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "escrita atômica não deveria deixar temporários: {leftovers:?}"
    );
}

#[test]
fn server_error_keeps_alert_in_persisted_queue_and_drains_after_recovery() {
    let healthy = Arc::new(AtomicBool::new(false));
    let handler_healthy = healthy.clone();
    let server = TestTelegramServer::start(move |_, _| {
        if handler_healthy.load(Ordering::SeqCst) {
            TestReply::Respond(TestResponse::ok())
        } else {
            TestReply::Respond(TestResponse::json(
                503,
                r#"{"ok":false,"description":"Service Unavailable"}"#,
            ))
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        2,
        Duration::from_millis(1),
    );
    let alert = test_alert("Temperatura alta", "CPU em 96 graus");

    let outcome = notifier
        .send_alert(&alert)
        .expect("falha 503 deveria enfileirar o alerta");

    assert_eq!(outcome, SendOutcome::Queued);
    assert_eq!(
        server.requests().len(),
        3,
        "deveria tentar 1 vez + 2 retries antes de enfileirar"
    );
    let queued = persisted_queue(&queue_path);
    let items = queued.as_array().expect("fila persistida deveria ser array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["title"], "Temperatura alta");
    assert_eq!(items[0]["message"], "CPU em 96 graus");
    assert_no_temp_files(dir.path());

    healthy.store(true, Ordering::SeqCst);
    let report = notifier.drain_queue().expect("drenagem após recuperação");

    assert_eq!(
        report,
        DrainReport {
            delivered: 1,
            remaining: 0
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4, "drenagem deveria enviar o alerta pendente");
    let text = requests[3].json_body()["text"]
        .as_str()
        .expect("texto enviado na drenagem")
        .to_string();
    assert!(text.contains("Temperatura alta"));
    assert!(text.contains("CPU em 96 graus"));
    assert_eq!(persisted_queue(&queue_path).as_array().unwrap().len(), 0);
    assert_no_temp_files(dir.path());

    let second = notifier.drain_queue().expect("fila vazia");
    assert_eq!(second, DrainReport::default());
    assert_eq!(server.requests().len(), 4);
}

#[test]
fn network_failure_keeps_alert_in_queue_and_drains_when_api_returns() {
    let healthy = Arc::new(AtomicBool::new(false));
    let handler_healthy = healthy.clone();
    let server = TestTelegramServer::start(move |_, _| {
        if handler_healthy.load(Ordering::SeqCst) {
            TestReply::Respond(TestResponse::ok())
        } else {
            TestReply::DropConnection
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );
    let alert = test_alert("Queda de energia", "Evento 41 detectado");

    let outcome = notifier
        .send_alert(&alert)
        .expect("falha de rede deveria enfileirar o alerta");

    assert_eq!(outcome, SendOutcome::Queued);
    assert_eq!(server.requests().len(), 1);
    let queued = persisted_queue(&queue_path);
    assert_eq!(queued.as_array().unwrap().len(), 1);
    assert_eq!(queued[0]["title"], "Queda de energia");

    healthy.store(true, Ordering::SeqCst);
    let report = notifier.drain_queue().expect("drenagem após API voltar");

    assert_eq!(
        report,
        DrainReport {
            delivered: 1,
            remaining: 0
        }
    );
    assert_eq!(server.requests().len(), 2);
    assert!(server.requests()[1]
        .json_body()["text"]
        .as_str()
        .unwrap()
        .contains("Evento 41 detectado"));
    assert_eq!(persisted_queue(&queue_path).as_array().unwrap().len(), 0);
}

#[test]
fn queue_is_reloaded_from_disk_after_restart() {
    let healthy = Arc::new(AtomicBool::new(false));
    let handler_healthy = healthy.clone();
    let server = TestTelegramServer::start(move |_, _| {
        if handler_healthy.load(Ordering::SeqCst) {
            TestReply::Respond(TestResponse::ok())
        } else {
            TestReply::Respond(TestResponse::json(503, r#"{"ok":false}"#))
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let alert_one = test_alert("Alerta um", "Primeiro pendente");
    let alert_two = test_alert("Alerta dois", "Segundo pendente");

    {
        let first_process = notifier_for(
            &server.url(),
            &queue_path,
            TOKEN,
            CHAT_ID,
            0,
            Duration::ZERO,
        );
        assert_eq!(
            first_process.send_alert(&alert_one).unwrap(),
            SendOutcome::Queued
        );
        assert_eq!(
            first_process.send_alert(&alert_two).unwrap(),
            SendOutcome::Queued
        );
    }

    assert_eq!(persisted_queue(&queue_path).as_array().unwrap().len(), 2);
    assert_eq!(server.requests().len(), 2);

    healthy.store(true, Ordering::SeqCst);
    let restarted = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );
    let report = restarted.drain_queue().expect("drenagem após reinício");

    assert_eq!(
        report,
        DrainReport {
            delivered: 2,
            remaining: 0
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    assert!(requests[2].json_body()["text"]
        .as_str()
        .unwrap()
        .contains("Alerta um"));
    assert!(requests[3].json_body()["text"]
        .as_str()
        .unwrap()
        .contains("Alerta dois"));
    assert_eq!(persisted_queue(&queue_path).as_array().unwrap().len(), 0);
}

#[test]
fn retries_with_exponential_backoff_until_api_recovers() {
    let server = TestTelegramServer::start(|_, index| {
        if index < 3 {
            TestReply::Respond(TestResponse::json(503, r#"{"ok":false}"#))
        } else {
            TestReply::Respond(TestResponse::ok())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        3,
        Duration::from_millis(10),
    );

    let started = Instant::now();
    let outcome = notifier
        .send_alert(&test_alert("Retry", "Voltou na quarta tentativa"))
        .expect("deveria entregar após retries");
    let elapsed = started.elapsed();

    assert_eq!(outcome, SendOutcome::Sent);
    assert_eq!(
        server.requests().len(),
        4,
        "deveria fazer 4 tentativas (1 + 3 retries)"
    );
    // 10ms + 20ms + 40ms = 70ms; um backoff linear daria 30ms.
    assert!(
        elapsed >= Duration::from_millis(65),
        "backoff deveria crescer exponencialmente, decorrido: {elapsed:?}"
    );
    assert!(
        !queue_path.exists(),
        "alerta entregue após retries não deveria ficar na fila"
    );
}
