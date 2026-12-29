use std::path::Path;

use pc_guard_core::config::TelegramConfig;
use pc_guard_notify::resolve_credentials;

fn config(token_env: &str, chat_env: &str, secrets_file: &Path) -> TelegramConfig {
    TelegramConfig {
        enabled: true,
        bot_token_env: token_env.to_string(),
        chat_id_env: chat_env.to_string(),
        secrets_file: secrets_file.to_string_lossy().to_string(),
        max_retries: 0,
        base_backoff_secs: 0,
    }
}

#[test]
fn env_vars_take_precedence_over_secrets_file() {
    let dir = tempfile::tempdir().unwrap();
    let secrets_path = dir.path().join("secrets.toml");
    std::fs::write(
        &secrets_path,
        "bot_token = \"file-token\"\nchat_id = \"file-chat\"\n",
    )
    .unwrap();

    let token_env = "PC_GUARD_TEST_ENV_TOKEN_PRECEDENCE";
    let chat_env = "PC_GUARD_TEST_ENV_CHAT_PRECEDENCE";
    std::env::set_var(token_env, "env-token");
    std::env::set_var(chat_env, "env-chat");

    let resolved = resolve_credentials(&config(token_env, chat_env, &secrets_path)).unwrap();

    assert_eq!(resolved.bot_token(), "env-token");
    assert_eq!(resolved.chat_id(), "env-chat");
    let debug = format!("{resolved:?}");
    assert!(!debug.contains("env-token"), "Debug vazou token: {debug}");
    assert!(
        !debug.contains("file-token"),
        "Debug vazou token do arquivo: {debug}"
    );

    std::env::remove_var(token_env);
    std::env::remove_var(chat_env);
}

#[test]
fn falls_back_to_nested_telegram_table_in_secrets_file() {
    let dir = tempfile::tempdir().unwrap();
    let secrets_path = dir.path().join("secrets.toml");
    std::fs::write(
        &secrets_path,
        "[telegram]\nbot_token = \"file-token-nested\"\nchat_id = \"file-chat-nested\"\n",
    )
    .unwrap();

    let token_env = "PC_GUARD_TEST_ENV_TOKEN_NESTED_MISSING";
    let chat_env = "PC_GUARD_TEST_ENV_CHAT_NESTED_MISSING";
    std::env::remove_var(token_env);
    std::env::remove_var(chat_env);

    let resolved = resolve_credentials(&config(token_env, chat_env, &secrets_path)).unwrap();

    assert_eq!(resolved.bot_token(), "file-token-nested");
    assert_eq!(resolved.chat_id(), "file-chat-nested");
    let debug = format!("{resolved:?}");
    assert!(
        !debug.contains("file-token-nested"),
        "Debug vazou token: {debug}"
    );
}

#[test]
fn reads_flat_secrets_file_when_env_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let secrets_path = dir.path().join("secrets.toml");
    std::fs::write(
        &secrets_path,
        "bot_token = \"flat-token\"\nchat_id = \"flat-chat\"\n",
    )
    .unwrap();

    let token_env = "PC_GUARD_TEST_ENV_TOKEN_FLAT_MISSING";
    let chat_env = "PC_GUARD_TEST_ENV_CHAT_FLAT_MISSING";
    std::env::remove_var(token_env);
    std::env::remove_var(chat_env);

    let resolved = resolve_credentials(&config(token_env, chat_env, &secrets_path)).unwrap();

    assert_eq!(resolved.bot_token(), "flat-token");
    assert_eq!(resolved.chat_id(), "flat-chat");
}

#[test]
fn missing_credentials_returns_error_without_secret_values() {
    let dir = tempfile::tempdir().unwrap();
    let secrets_path = dir.path().join("missing-secrets.toml");

    let token_env = "PC_GUARD_TEST_ENV_TOKEN_ABSENT";
    let chat_env = "PC_GUARD_TEST_ENV_CHAT_ABSENT";
    std::env::remove_var(token_env);
    std::env::remove_var(chat_env);

    let error = resolve_credentials(&config(token_env, chat_env, &secrets_path))
        .expect_err("sem credenciais deveria falhar");
    let text = format!("{error} {error:?}");
    assert!(
        text.contains("bot_token") || text.contains("credencial"),
        "erro deveria explicar credencial ausente: {text}"
    );
}
