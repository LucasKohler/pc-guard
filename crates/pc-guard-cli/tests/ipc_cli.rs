use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_ipc::{serve_connection, FnHandler, NamedPipeListener};
use serde_json::json;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_pipe_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("relógio após epoch")
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!(
        r"\\.\pipe\pc-guard-cli-test-{}-{}-{}",
        std::process::id(),
        nanos,
        n
    )
}

// Mock: o daemon pc-guard está fora do escopo desta tarefa, então um Named Pipe
// real é servido por um handler controlado para observar o comando IPC e responder.
async fn run_cli_with_mock<F>(args: &[&str], respond: F) -> (std::process::Output, Vec<IpcRequest>)
where
    F: Fn(&IpcRequest) -> IpcResponse + Send + Sync + 'static,
{
    let pipe = unique_pipe_name();
    let mut listener = NamedPipeListener::bind(&pipe).expect("criar Named Pipe mock");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_in_handler = Arc::clone(&seen);

    let handler = FnHandler::new(move |request: IpcRequest| {
        seen_in_handler.lock().unwrap().push(request.clone());
        std::future::ready(respond(&request))
    });

    let server = tokio::spawn(async move {
        let conn = listener.accept().await.expect("aceitar conexão do CLI");
        serve_connection(conn, handler)
            .await
            .expect("atender conexão do CLI");
    });

    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_pc-guard"))
            .arg("--pipe")
            .arg(&pipe)
            .args(args)
            .output(),
    )
    .await
    .expect("timeout executando pc-guard")
    .expect("executar pc-guard");

    // Espera o servidor encerrar após o CLI fechar a conexão.
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
    let requests = seen.lock().unwrap().clone();
    (output, requests)
}

#[tokio::test]
async fn status_queries_daemon_over_pipe_and_prints_response_payload() {
    // Mock: daemon fora do escopo; Named Pipe real com resposta controlada.
    let (out, requests) = run_cli_with_mock(&["status"], |request| match &request.command {
        IpcCommand::GetStatus => IpcResponse::success(
            request,
            Some(json!({"state": "running", "active_profile": "trabalho"})),
        ),
        other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
    })
    .await;

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("running") && stdout.contains("trabalho"),
        "saída do status deve mostrar o payload do daemon: {stdout}"
    );
    assert_eq!(requests.len(), 1, "deve enviar exatamente um pedido IPC");
    assert_eq!(requests[0].command, IpcCommand::GetStatus);
}

#[tokio::test]
async fn profile_apply_dry_run_sends_name_and_flag_and_prints_result() {
    // Mock: daemon fora do escopo; Named Pipe real com resposta controlada.
    let (out, requests) = run_cli_with_mock(
        &["profile", "apply", "jogo", "--dry-run"],
        |request| match &request.command {
            IpcCommand::ApplyProfile { name, dry_run, .. } => IpcResponse::success(
                request,
                Some(json!({
                    "profile": name,
                    "dry_run": dry_run,
                    "actions": ["resolucao 1920x1080@60"]
                })),
            ),
            other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
        },
    )
    .await;

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("jogo")
            && stdout.contains("dry_run")
            && stdout.contains("true")
            && stdout.contains("1920x1080@60"),
        "saída deve mostrar o resultado do apply: {stdout}"
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].command,
        IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: true,
            force: false,
        }
    );
}

#[tokio::test]
async fn profile_apply_without_flag_sends_dry_run_false_by_default() {
    // Mock: daemon fora do escopo; Named Pipe real com resposta controlada.
    let (out, requests) =
        run_cli_with_mock(
            &["profile", "apply", "trabalho"],
            |request| match &request.command {
                IpcCommand::ApplyProfile { name, dry_run, .. } => IpcResponse::success(
                    request,
                    Some(json!({"profile": name, "dry_run": dry_run})),
                ),
                other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
            },
        )
        .await;

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        requests[0].command,
        IpcCommand::ApplyProfile {
            name: "trabalho".to_string(),
            dry_run: false,
            force: false,
        }
    );
}

#[tokio::test]
async fn profile_list_and_revert_send_expected_commands() {
    // Mock: daemon fora do escopo; Named Pipe real com resposta controlada.
    let (list_out, list_requests) =
        run_cli_with_mock(&["profile", "list"], |request| match &request.command {
            IpcCommand::ListProfiles => {
                IpcResponse::success(request, Some(json!({"profiles": ["trabalho", "jogo"]})))
            }
            other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
        })
        .await;
    assert!(
        list_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&list_out.stderr)
    );
    let list_stdout = String::from_utf8_lossy(&list_out.stdout);
    assert!(
        list_stdout.contains("trabalho") && list_stdout.contains("jogo"),
        "lista deve mostrar perfis: {list_stdout}"
    );
    assert_eq!(list_requests[0].command, IpcCommand::ListProfiles);

    let (revert_out, revert_requests) =
        run_cli_with_mock(&["profile", "revert"], |request| match &request.command {
            IpcCommand::RevertProfile => {
                IpcResponse::success(request, Some(json!({"reverted": true})))
            }
            other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
        })
        .await;
    assert!(
        revert_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&revert_out.stderr)
    );
    let revert_stdout = String::from_utf8_lossy(&revert_out.stdout);
    assert!(revert_stdout.contains("true"), "{revert_stdout}");
    assert_eq!(revert_requests[0].command, IpcCommand::RevertProfile);
}

#[tokio::test]
async fn config_reload_and_test_alert_send_expected_commands() {
    // Mock: daemon fora do escopo; Named Pipe real com resposta controlada.
    let (reload_out, reload_requests) =
        run_cli_with_mock(&["config", "reload"], |request| match &request.command {
            IpcCommand::ReloadConfig => {
                IpcResponse::success(request, Some(json!({"reloaded": true})))
            }
            other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
        })
        .await;
    assert!(
        reload_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&reload_out.stderr)
    );
    assert_eq!(reload_requests[0].command, IpcCommand::ReloadConfig);

    let (alert_out, alert_requests) = run_cli_with_mock(
        &["test-alert", "--message", "teste manual"],
        |request| match &request.command {
            IpcCommand::SendTestAlert { message } => {
                IpcResponse::success(request, Some(json!({"sent": true, "message": message})))
            }
            other => IpcResponse::error(request, format!("comando inesperado: {other:?}")),
        },
    )
    .await;
    assert!(
        alert_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&alert_out.stderr)
    );
    assert_eq!(
        alert_requests[0].command,
        IpcCommand::SendTestAlert {
            message: Some("teste manual".to_string()),
        }
    );
}

#[tokio::test]
async fn daemon_error_response_returns_nonzero_with_message() {
    // Mock: daemon fora do escopo; simula erro de regra de negócio difícil de provocar sem o daemon.
    let (out, requests) = run_cli_with_mock(&["status"], |request| {
        IpcResponse::error(request, "falha controlada do daemon")
    })
    .await;

    assert!(!out.status.success(), "resposta ok=false deve falhar");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("falha controlada do daemon"),
        "stderr deve mostrar o erro do daemon: {stderr}"
    );
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn hanging_daemon_times_out_and_returns_nonzero_with_clear_message() {
    // Mock: simula daemon que aceita a conexão e nunca responde; falha difícil de provocar sem o daemon real.
    let pipe = unique_pipe_name();
    let mut listener = NamedPipeListener::bind(&pipe).expect("criar Named Pipe mock");
    let server = tokio::spawn(async move {
        let conn = listener.accept().await.expect("aceitar conexão do CLI");
        let (read_half, write_half) = tokio::io::split(conn);
        let mut reader = tokio::io::BufReader::new(read_half);
        let _ = pc_guard_ipc::read_raw_line(&mut reader).await;
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(write_half);
    });

    let out = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_pc-guard"))
            .env("PC_GUARD_IPC_TIMEOUT_MS", "250")
            .arg("--pipe")
            .arg(&pipe)
            .arg("status")
            .output(),
    )
    .await
    .expect("timeout aguardando o CLI encerrar")
    .expect("executar pc-guard");
    server.abort();

    assert!(
        !out.status.success(),
        "daemon que não responde deve fazer o CLI sair com erro"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("tempo limite")
            && stderr.contains("Named Pipe")
            && stderr.contains("pc-guard-cli-test-"),
        "mensagem clara de timeout citando o pipe: {stderr}"
    );
    assert!(
        stderr.contains("250"),
        "mensagem deve informar o tempo limite configurado: {stderr}"
    );
}

#[tokio::test]
async fn config_reload_rejects_config_option_without_contacting_pipe() {
    let pipe = unique_pipe_name();
    let config_path = std::env::temp_dir().join("pc-guard-config-nao-usada.toml");
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_pc-guard"))
            .arg("--pipe")
            .arg(&pipe)
            .arg("--config")
            .arg(&config_path)
            .args(["config", "reload"])
            .output(),
    )
    .await
    .expect("timeout executando pc-guard")
    .expect("executar pc-guard");

    assert!(!out.status.success(), "config reload --config deve falhar");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("config reload") && stderr.contains("--config"),
        "erro deve explicar que config reload não aceita --config: {stderr}"
    );
    assert!(
        !stderr.contains("Named Pipe"),
        "deve rejeitar --config antes de tentar conectar ao pipe: {stderr}"
    );
}

#[tokio::test]
async fn unavailable_named_pipe_returns_nonzero_with_clear_message() {
    let pipe = unique_pipe_name();
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(env!("CARGO_BIN_EXE_pc-guard"))
            .arg("--pipe")
            .arg(&pipe)
            .arg("status")
            .output(),
    )
    .await
    .expect("timeout executando pc-guard")
    .expect("executar pc-guard");

    assert!(
        !out.status.success(),
        "Named Pipe ausente deve retornar código diferente de zero"
    );
    assert_ne!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Named Pipe") && stderr.contains("indisponível"),
        "mensagem clara sobre Named Pipe indisponível: {stderr}"
    );
    assert!(
        stderr.contains("pc-guard-cli-test-"),
        "mensagem deve citar o pipe usado: {stderr}"
    );
}
