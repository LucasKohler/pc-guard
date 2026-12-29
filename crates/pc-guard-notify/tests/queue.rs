mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use common::{
    notifier_for, test_alert, LogBuffer, RecordedRequest, TestReply, TestResponse,
    TestTelegramServer,
};
use pc_guard_notify::{DrainReport, NotifyError, SendOutcome};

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

fn write_queue(queue_path: &std::path::Path, alerts: &[(&str, &str)]) {
    let payload: Vec<serde_json::Value> = alerts
        .iter()
        .map(|(title, message)| serde_json::json!({"title": title, "message": message}))
        .collect();
    std::fs::write(queue_path, serde_json::to_vec(&payload).unwrap()).unwrap();
}

fn queue_titles(queue_path: &std::path::Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(queue_path) else {
        return Vec::new();
    };
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let value: serde_json::Value = serde_json::from_str(&raw).expect("fila JSON válida");
    value
        .as_array()
        .expect("fila deveria ser array")
        .iter()
        .map(|item| item["title"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn requested_text(request: &RecordedRequest) -> String {
    request.json_body()["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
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
    let items = queued
        .as_array()
        .expect("fila persistida deveria ser array");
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
    assert_eq!(
        requests.len(),
        4,
        "drenagem deveria enviar o alerta pendente"
    );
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
    assert!(server.requests()[1].json_body()["text"]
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

#[test]
fn send_alert_drains_existing_queue_in_fifo_order_before_new_alert() {
    let server = TestTelegramServer::start(|_, _| TestReply::Respond(TestResponse::ok()));
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(&queue_path, &[("Alerta A", "pendente antigo")]);
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );

    let outcome = notifier
        .send_alert(&test_alert("Alerta B", "novo alerta"))
        .unwrap();

    assert_eq!(outcome, SendOutcome::Sent);
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "deveria entregar A e B");
    assert!(
        requested_text(&requests[0]).contains("Alerta A"),
        "A deveria ser entregue antes de B: {}",
        requested_text(&requests[0])
    );
    assert!(requested_text(&requests[1]).contains("Alerta B"));
    assert!(queue_titles(&queue_path).is_empty());
    assert_no_temp_files(dir.path());
}

#[test]
fn send_alert_persists_new_alert_behind_pending_queue_before_draining() {
    let server = TestTelegramServer::start(|_, index| {
        if index == 0 {
            std::thread::sleep(Duration::from_millis(300));
        }
        TestReply::Respond(TestResponse::ok())
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(&queue_path, &[("Alerta A", "pendente antigo")]);
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );
    let alert_b = test_alert("Alerta B", "novo alerta");
    let handle = std::thread::spawn(move || notifier.send_alert(&alert_b));

    let deadline = Instant::now() + Duration::from_millis(250);
    let mut observed_while_in_flight = false;
    while Instant::now() < deadline {
        if queue_titles(&queue_path) == vec!["Alerta A".to_string(), "Alerta B".to_string()] {
            observed_while_in_flight = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let outcome = handle.join().unwrap().unwrap();
    assert!(
        observed_while_in_flight,
        "B deveria ser persistido atrás de A antes da drenagem começar"
    );
    assert_eq!(outcome, SendOutcome::Sent);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requested_text(&requests[0]).contains("Alerta A"));
    assert!(requested_text(&requests[1]).contains("Alerta B"));
    assert!(queue_titles(&queue_path).is_empty());
}

#[test]
fn pending_queue_blocks_newer_alert_and_drains_fifo_when_api_recovers() {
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
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );

    assert_eq!(
        notifier
            .send_alert(&test_alert("Alerta A", "primeiro"))
            .unwrap(),
        SendOutcome::Queued
    );
    assert_eq!(
        notifier
            .send_alert(&test_alert("Alerta B", "segundo"))
            .unwrap(),
        SendOutcome::Queued
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requested_text(&requests[0]).contains("Alerta A"));
    assert!(
        requested_text(&requests[1]).contains("Alerta A"),
        "B não pode ser tentado antes de A: {}",
        requested_text(&requests[1])
    );
    assert_eq!(
        queue_titles(&queue_path),
        vec!["Alerta A".to_string(), "Alerta B".to_string()]
    );

    healthy.store(true, Ordering::SeqCst);
    let report = notifier.drain_queue().unwrap();

    assert_eq!(
        report,
        DrainReport {
            delivered: 2,
            remaining: 0
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    assert!(requested_text(&requests[2]).contains("Alerta A"));
    assert!(requested_text(&requests[3]).contains("Alerta B"));
}

#[test]
fn first_retryable_failure_persists_alert_before_backoff() {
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
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        1,
        Duration::from_millis(400),
    );
    let alert = test_alert(
        "Alerta durante backoff",
        "precisa persistir antes de dormir",
    );
    let handle = std::thread::spawn(move || notifier.send_alert(&alert));

    let deadline = Instant::now() + Duration::from_millis(300);
    let mut persisted_during_backoff = false;
    while Instant::now() < deadline {
        if queue_titles(&queue_path) == vec!["Alerta durante backoff".to_string()]
            && server.requests().len() == 1
        {
            persisted_during_backoff = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    healthy.store(true, Ordering::SeqCst);
    let outcome = handle.join().unwrap().unwrap();

    assert!(
        persisted_during_backoff,
        "alerta deveria estar em alert-queue.json durante o backoff"
    );
    assert_eq!(outcome, SendOutcome::Sent);
    assert_eq!(server.requests().len(), 2);
    assert!(queue_titles(&queue_path).is_empty());
}

#[test]
fn drain_removes_http_400_item_and_continues_to_next() {
    let server = TestTelegramServer::start(|request, _| {
        if requested_text(request).contains("Alerta ruim") {
            TestReply::Respond(TestResponse::json(
                400,
                r#"{"ok":false,"description":"Bad Request"}"#,
            ))
        } else {
            TestReply::Respond(TestResponse::ok())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(
        &queue_path,
        &[("Alerta ruim", "rejeitado"), ("Alerta bom", "entregue")],
    );
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        2,
        Duration::from_millis(1),
    );
    let logs = LogBuffer::new();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(logs.writer())
        .finish();

    let report = tracing::subscriber::with_default(subscriber, || notifier.drain_queue()).unwrap();

    assert_eq!(
        report,
        DrainReport {
            delivered: 1,
            remaining: 0
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "400 não deve retentar nem bloquear B");
    assert!(requested_text(&requests[0]).contains("Alerta ruim"));
    assert!(requested_text(&requests[1]).contains("Alerta bom"));
    assert!(queue_titles(&queue_path).is_empty());
    let log_text = logs.contents();
    assert!(
        log_text.contains("removido da fila"),
        "remoção por rejeição deveria ser logada: {log_text}"
    );
}

#[test]
fn drain_removes_api_rejected_item_and_continues_to_next() {
    let server = TestTelegramServer::start(|request, _| {
        if requested_text(request).contains("Rejeitada") {
            TestReply::Respond(TestResponse::json(
                200,
                r#"{"ok":false,"description":"Bad Request: message text"}"#,
            ))
        } else {
            TestReply::Respond(TestResponse::ok())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(
        &queue_path,
        &[("Rejeitada", "api rejeitou"), ("Válida", "entregue")],
    );
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        2,
        Duration::from_millis(1),
    );

    let report = notifier.drain_queue().unwrap();

    assert_eq!(
        report,
        DrainReport {
            delivered: 1,
            remaining: 0
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requested_text(&requests[0]).contains("Rejeitada"));
    assert!(requested_text(&requests[1]).contains("Válida"));
    assert!(queue_titles(&queue_path).is_empty());
}

#[test]
fn http_2xx_with_invalid_body_is_retryable_and_keeps_alert_queued() {
    let healthy = Arc::new(AtomicBool::new(false));
    let handler_healthy = healthy.clone();
    let server = TestTelegramServer::start(move |_, _| {
        if handler_healthy.load(Ordering::SeqCst) {
            TestReply::Respond(TestResponse::ok())
        } else {
            TestReply::Respond(TestResponse::json(200, "<html>gateway</html>"))
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        1,
        Duration::from_millis(1),
    );

    let outcome = notifier
        .send_alert(&test_alert("HTML inválido", "não confirmado"))
        .unwrap();

    assert_eq!(
        outcome,
        SendOutcome::Queued,
        "corpo inválido em 2xx não confirma entrega"
    );
    assert_eq!(queue_titles(&queue_path), vec!["HTML inválido".to_string()]);
    let report = notifier.drain_queue().unwrap();
    assert_eq!(
        report,
        DrainReport {
            delivered: 0,
            remaining: 1
        }
    );
    assert_eq!(queue_titles(&queue_path), vec!["HTML inválido".to_string()]);

    healthy.store(true, Ordering::SeqCst);
    let report = notifier.drain_queue().unwrap();
    assert_eq!(
        report,
        DrainReport {
            delivered: 1,
            remaining: 0
        }
    );
    assert!(queue_titles(&queue_path).is_empty());
}

#[test]
fn drain_stops_on_auth_error_and_keeps_queue_intact() {
    let server = TestTelegramServer::start(|_, _| {
        TestReply::Respond(TestResponse::json(
            401,
            r#"{"ok":false,"description":"Unauthorized"}"#,
        ))
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(
        &queue_path,
        &[("Alerta A", "primeiro"), ("Alerta B", "segundo")],
    );
    let notifier = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        2,
        Duration::from_millis(1),
    );

    let error = notifier
        .drain_queue()
        .expect_err("401 deve interromper a drenagem");

    assert!(matches!(error, NotifyError::HttpStatus { status: 401 }));
    assert_eq!(server.requests().len(), 1, "401 não retenta nem drena B");
    assert_eq!(
        queue_titles(&queue_path),
        vec!["Alerta A".to_string(), "Alerta B".to_string()]
    );
}

#[test]
fn two_notifier_instances_share_queue_lock_and_deliver_fifo_without_loss() {
    let server = TestTelegramServer::start(|_, index| {
        if index == 0 {
            std::thread::sleep(Duration::from_millis(300));
        }
        TestReply::Respond(TestResponse::ok())
    });
    let dir = tempfile::tempdir().unwrap();
    let queue_path = dir.path().join("alert-queue.json");
    write_queue(&queue_path, &[("Inicial", "na fila persistida")]);
    let notifier_one = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );
    let notifier_two = notifier_for(
        &server.url(),
        &queue_path,
        TOKEN,
        CHAT_ID,
        0,
        Duration::ZERO,
    );
    let barrier = Arc::new(Barrier::new(2));

    let barrier_one = barrier.clone();
    let alert_a = test_alert("Alerta A", "thread 1");
    let handle_one = std::thread::spawn(move || {
        barrier_one.wait();
        notifier_one.send_alert(&alert_a)
    });
    let barrier_two = barrier.clone();
    let alert_b = test_alert("Alerta B", "thread 2");
    let handle_two = std::thread::spawn(move || {
        barrier_two.wait();
        notifier_two.send_alert(&alert_b)
    });

    assert_eq!(handle_one.join().unwrap().unwrap(), SendOutcome::Sent);
    assert_eq!(handle_two.join().unwrap().unwrap(), SendOutcome::Sent);

    let requests = server.requests();
    let texts: Vec<String> = requests.iter().map(requested_text).collect();
    assert_eq!(
        texts.len(),
        3,
        "Inicial, A e B deveriam ser entregues exatamente uma vez: {texts:?}"
    );
    assert!(
        texts[0].contains("Inicial"),
        "a fila persistida deveria ser drenada primeiro: {texts:?}"
    );
    assert_eq!(
        texts.iter().filter(|text| text.contains("Inicial")).count(),
        1,
        "alerta da fila não pode duplicar: {texts:?}"
    );
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.contains("Alerta A"))
            .count(),
        1,
        "Alerta A não pode sumir nem duplicar: {texts:?}"
    );
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.contains("Alerta B"))
            .count(),
        1,
        "Alerta B não pode sumir nem duplicar: {texts:?}"
    );
    assert!(queue_titles(&queue_path).is_empty());
}
