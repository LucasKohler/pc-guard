use std::fs;
use std::process::{Command, Stdio};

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
    assert!(
        path.exists(),
        "config.toml não foi criado em {}",
        path.display()
    );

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
fn config_init_without_force_uses_create_new_with_single_winner() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");

    let first = pc_guard()
        .arg("--config")
        .arg(&path)
        .args(["config", "init"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("iniciar primeiro config init");
    let second = pc_guard()
        .arg("--config")
        .arg(&path)
        .args(["config", "init"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("iniciar segundo config init");

    let first_out = first
        .wait_with_output()
        .expect("aguardar primeiro config init");
    let second_out = second
        .wait_with_output()
        .expect("aguardar segundo config init");

    let successes = [first_out.status.success(), second_out.status.success()]
        .into_iter()
        .filter(|ok| *ok)
        .count();
    assert_eq!(
        successes,
        1,
        "apenas um config init concorrente deve vencer; primeiro stderr: {}; segundo stderr: {}",
        String::from_utf8_lossy(&first_out.stderr),
        String::from_utf8_lossy(&second_out.stderr)
    );

    let failure = if first_out.status.success() {
        &second_out
    } else {
        &first_out
    };
    assert!(!failure.status.success());
    let failure_stderr = String::from_utf8_lossy(&failure.stderr);
    assert!(
        failure_stderr.contains("já existe") && failure_stderr.contains("--force"),
        "perdedor deve receber erro de arquivo existente sem truncar: {failure_stderr}"
    );

    let text = fs::read_to_string(&path).expect("ler config criada");
    AppConfig::from_toml_str(&text).expect("arquivo final deve estar completo e válido");

    let names: Vec<String> = fs::read_dir(dir.path())
        .expect("listar diretório temporário")
        .map(|entry| {
            entry
                .expect("entrada")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec!["config.toml".to_string()],
        "não devem restar arquivos temporários: {names:?}"
    );
}

#[test]
fn config_init_force_replaces_atomically_without_leaving_temp_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(&path, "conteudo antigo incompleto").expect("escrever config antiga");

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

    let loaded = AppConfig::load(&path).expect("config substituída deve ser válida");
    assert_eq!(loaded, AppConfig::default_starter());

    let names: Vec<String> = fs::read_dir(dir.path())
        .expect("listar diretório temporário")
        .map(|entry| {
            entry
                .expect("entrada")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec!["config.toml".to_string()],
        "não devem restar arquivos temporários: {names:?}"
    );
}

#[test]
fn config_init_force_failure_preserves_target_and_cleans_temp_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("config.toml");
    fs::create_dir(&target).expect("criar diretório no lugar do arquivo");
    let marker = target.join("keep.txt");
    fs::write(&marker, "manter").expect("escrever marcador");

    let out = pc_guard()
        .arg("--config")
        .arg(&target)
        .args(["config", "init", "--force"])
        .output()
        .expect("executar config init --force com alvo inválido");
    assert!(
        !out.status.success(),
        "substituir diretório existente deve falhar"
    );
    assert!(target.is_dir(), "alvo original deve permanecer intacto");
    assert_eq!(fs::read_to_string(&marker).expect("ler marcador"), "manter");

    let names: Vec<String> = fs::read_dir(dir.path())
        .expect("listar diretório temporário")
        .map(|entry| {
            entry
                .expect("entrada")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec!["config.toml".to_string()],
        "arquivo temporário deve ser removido após falha: {names:?}"
    );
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
