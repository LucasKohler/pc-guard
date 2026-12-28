use std::fs;
use std::process::Command;

use pc_guard_core::config::{AppConfig, STARTER_PROFILES};

fn pc_guard() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pc-guard"))
}

#[test]
fn config_init_creates_valid_default_config_in_nested_temp_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("subpasta").join("config.toml");

    let out = pc_guard()
        .arg("--config")
        .arg(&path)
        .args(["config", "init"])
        .output()
        .expect("executar config init");

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(path.exists(), "config.toml não foi criado em {}", path.display());

    let text = fs::read_to_string(&path).expect("ler config criada");
    let loaded = AppConfig::from_toml_str(&text).expect("config gerada deve ser TOML válido");
    for profile in STARTER_PROFILES {
        assert!(
            loaded.profiles.contains_key(profile),
            "perfil inicial ausente na config gerada: {profile}"
        );
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("config.toml"),
        "saída deve informar o arquivo criado: {stdout}"
    );
}

#[test]
fn config_init_refuses_overwrite_without_force_and_force_replaces_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(&path, "conteudo original").expect("escrever sentinela");

    let out = pc_guard()
        .arg("--config")
        .arg(&path)
        .args(["config", "init"])
        .output()
        .expect("executar config init sem force");
    assert!(!out.status.success(), "não deve sobrescrever sem --force");
    assert_eq!(
        fs::read_to_string(&path).expect("ler sentinela"),
        "conteudo original"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("já existe") && stderr.contains("--force"),
        "mensagem deve orientar o uso de --force: {stderr}"
    );

    let out = pc_guard()
        .arg("--config")
        .arg(&path)
        .args(["config", "init", "--force"])
        .output()
        .expect("executar config init --force");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let loaded = AppConfig::load(&path).expect("config sobrescrita deve ser válida");
    assert_eq!(loaded, AppConfig::default_starter());
}

#[test]
fn config_validate_accepts_valid_and_rejects_invalid_or_missing_in_temp_dir() {
    let dir = tempfile::tempdir().expect("tempdir");

    let valid = dir.path().join("valid.toml");
    let valid_toml = AppConfig::default_starter()
        .to_toml_string()
        .expect("serializar config padrão");
    fs::write(&valid, &valid_toml).expect("escrever config válida");

    let out = pc_guard()
        .arg("--config")
        .arg(&valid)
        .args(["config", "validate"])
        .output()
        .expect("executar config validate válida");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.to_lowercase().contains("válida") || stdout.to_lowercase().contains("valida"),
        "saída deve confirmar config válida: {stdout}"
    );

    let invalid = dir.path().join("invalid.toml");
    let invalid_toml = valid_toml.replace("refresh_hz = 2", "refresh_hz = 0");
    assert!(
        invalid_toml.contains("refresh_hz = 0"),
        "substituição de refresh_hz não ocorreu no TOML gerado"
    );
    fs::write(&invalid, invalid_toml).expect("escrever config inválida");

    let out = pc_guard()
        .arg("--config")
        .arg(&invalid)
        .args(["config", "validate"])
        .output()
        .expect("executar config validate inválida");
    assert!(!out.status.success(), "config inválida deve retornar erro");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("refresh_hz") && stderr.contains("maior que zero"),
        "erro deve explicar refresh_hz inválido: {stderr}"
    );

    let missing = dir.path().join("nao-existe.toml");
    let out = pc_guard()
        .arg("--config")
        .arg(&missing)
        .args(["config", "validate"])
        .output()
        .expect("executar config validate em arquivo ausente");
    assert!(!out.status.success(), "arquivo ausente deve retornar erro");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("nao-existe.toml"),
        "erro deve citar o arquivo ausente: {stderr}"
    );
}
