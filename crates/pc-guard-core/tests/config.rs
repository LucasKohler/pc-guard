use pc_guard_core::config::{AppConfig, ConfigError, STARTER_PROFILES};

fn toml_with_refresh(refresh: &str) -> String {
    format!(
        r#"
[general]
log_level = "info"
start_minimized = false

[telegram]
enabled = false
bot_token_env = "PC_GUARD_TELEGRAM_TOKEN"
chat_id_env = "PC_GUARD_TELEGRAM_CHAT_ID"
secrets_file = "secrets.toml"
max_retries = 3
base_backoff_secs = 2

[power]
enabled = true
poll_interval_secs = 5
event_ids = [41, 6008]

[thermal]
refresh_hz = {refresh}
cpu_warn_c = 80.0
cpu_crit_c = 95.0
gpu_warn_c = 75.0
gpu_crit_c = 88.0
hysteresis_c = 5.0
sustain_secs = 4
cooldown_secs = 20
fan_zero_rpm_guard_temp_c = 55.0
fan_zero_rpm_cycles = 3
notify_recovery = true

[profiles.trabalho]
description = "Trabalho"
power_plan = "Equilibrado"
displays = [{{ name = "Principal", device = "\\\\.\\DISPLAY1", width = 2560, height = 1440, refresh_hz = 120 }}]
launch_apps = [{{ name = "Outlook", executable = "outlook.exe", args = [] }}]
close_apps = ["steam"]
"#
    )
}

#[test]
fn default_starter_has_required_profiles_and_sections() {
    let cfg = AppConfig::default_starter();

    assert!(cfg.validate().is_ok(), "config padrão deve ser válida");
    assert!(cfg.thermal.refresh_hz > 0);
    for profile in STARTER_PROFILES {
        assert!(
            cfg.profiles.contains_key(profile),
            "perfil inicial ausente: {profile}"
        );
    }
    assert_eq!(cfg.profiles.len(), STARTER_PROFILES.len());

    let toml = cfg.to_toml_string().expect("serializar TOML");
    for section in [
        "[general]",
        "[telegram]",
        "[power]",
        "[thermal]",
        "[profiles.",
    ] {
        assert!(
            toml.contains(section),
            "seção ausente no TOML: {section}\n{toml}"
        );
    }

    let reparsed = AppConfig::from_toml_str(&toml).expect("reparsear TOML");
    assert_eq!(reparsed, cfg);
}

#[test]
fn telegram_config_uses_environment_and_secrets_contract_without_plaintext_token() {
    let cfg = AppConfig::default_starter();
    let telegram = &cfg.telegram;

    assert_eq!(telegram.bot_token_env, "PC_GUARD_TELEGRAM_TOKEN");
    assert!(!telegram.chat_id_env.is_empty());
    assert!(!telegram.secrets_file.is_empty());
    assert!(telegram.max_retries > 0);
    assert!(telegram.base_backoff_secs > 0);

    let toml = cfg.to_toml_string().expect("serializar TOML");
    for key in [
        "bot_token_env",
        "chat_id_env",
        "secrets_file",
        "max_retries",
        "base_backoff_secs",
    ] {
        assert!(toml.contains(key), "chave ausente no TOML: {key}\n{toml}");
    }
    assert!(
        toml.contains("bot_token_env = \"PC_GUARD_TELEGRAM_TOKEN\""),
        "ambiente padrão do token ausente/incorreto:\n{toml}"
    );
    assert!(
        !toml.contains("bot_token ="),
        "não deve serializar bot_token em claro:\n{toml}"
    );
    assert!(
        !toml.contains("chat_id ="),
        "não deve serializar chat_id em claro:\n{toml}"
    );

    let reparsed = AppConfig::from_toml_str(&toml).expect("reparsear TOML");
    assert_eq!(reparsed.telegram, cfg.telegram);
}

#[test]
fn profile_vectors_default_and_only_power_plan_and_close_apps_is_accepted() {
    let toml = format!(
        "{}\n[profiles.minimo]\npower_plan = \"Equilibrado\"\nclose_apps = [\"steam\", \"discord\"]\n",
        toml_with_refresh("2")
    );
    let cfg = AppConfig::from_toml_str(&toml).expect("perfil mínimo deve ser aceito");
    let profile = cfg.profiles.get("minimo").expect("perfil minimo");

    assert_eq!(profile.power_plan.as_deref(), Some("Equilibrado"));
    assert_eq!(profile.close_apps, vec!["steam", "discord"]);
    assert!(profile.description.is_empty());
    assert!(profile.displays.is_empty());
    assert!(profile.launch_apps.is_empty());
}

#[test]
fn profile_without_power_plan_is_valid_and_none() {
    let toml = format!(
        "{}\n[profiles.sem_plano]\nclose_apps = [\"steam\"]\n",
        toml_with_refresh("2")
    );
    let cfg = AppConfig::from_toml_str(&toml).expect("perfil sem power_plan deve ser aceito");
    let profile = cfg.profiles.get("sem_plano").expect("perfil sem_plano");

    assert_eq!(profile.power_plan, None);
    assert_eq!(profile.close_apps, vec!["steam"]);
    assert!(profile.description.is_empty());
    assert!(profile.displays.is_empty());
    assert!(profile.launch_apps.is_empty());
}

#[test]
fn starter_profiles_use_displays_with_device_and_launch_apps() {
    let cfg = AppConfig::default_starter();
    let trabalho = cfg.profiles.get("trabalho").unwrap();
    assert!(trabalho.power_plan.is_none());
    assert!(trabalho.displays.is_empty());
    assert!(trabalho.launch_apps.is_empty());
    assert!(trabalho.close_apps.is_empty());

    let jogo = cfg.profiles.get("jogo").unwrap();
    assert!(jogo.power_plan.is_none());
    assert!(jogo.displays.is_empty());

    assert!(
        !cfg.profiles.contains_key("parsec"),
        "parsec não é perfil; o overlay fica em [parsec]"
    );
    assert_eq!(cfg.parsec.mode.width, 1920);
    assert_eq!(cfg.parsec.mode.height, 1080);
    assert_eq!(cfg.parsec.mode.refresh_hz, 60);
}

#[test]
fn legacy_profiles_parsec_is_ignored_instead_of_failing_validation() {
    let mut cfg = AppConfig::default_starter();
    let mut toml = cfg.to_toml_string().expect("serializar starter");
    toml.push_str(
        r#"
[profiles.parsec]
description = "legado"
"#,
    );
    let parsed =
        AppConfig::from_toml_str(&toml).expect("config com [profiles.parsec] deve carregar");
    assert!(!parsed.profiles.contains_key("parsec"));
    assert!(parsed.profiles.contains_key("trabalho"));
    assert!(parsed.profiles.contains_key("jogo"));
    cfg.profiles.insert(
        "parsec".to_string(),
        pc_guard_core::config::ProfileConfig {
            description: "ainda em memória".to_string(),
            power_plan: None,
            displays: vec![],
            launch_apps: vec![],
            close_apps: vec![],
        },
    );
    assert!(
        cfg.validate().is_ok(),
        "validate não deve falhar só porque o mapa ainda tem parsec"
    );
}

#[test]
fn rejects_blank_power_plan_and_empty_display_device() {
    let mut cfg = AppConfig::default_starter();
    cfg.profiles.get_mut("trabalho").unwrap().power_plan = Some("   ".to_string());
    assert!(
        matches!(cfg.validate(), Err(ConfigError::InvalidValue(_))),
        "power_plan só com espaços deve ser rejeitado"
    );

    let mut cfg = AppConfig::default_starter();
    cfg.profiles
        .get_mut("trabalho")
        .unwrap()
        .displays
        .push(pc_guard_core::config::DisplayTarget {
            name: "Principal".into(),
            device: "  ".into(),
            width: 1920,
            height: 1080,
            refresh_hz: 60,
        });
    assert!(
        matches!(cfg.validate(), Err(ConfigError::InvalidValue(_))),
        "display.device vazio deve ser rejeitado"
    );

    let toml =
        toml_with_refresh("2").replace("device = \"\\\\\\\\.\\\\DISPLAY1\"", "device = \"\"");
    let err = AppConfig::from_toml_str(&toml).expect_err("device vazio no TOML deve falhar");
    assert!(
        matches!(err, ConfigError::InvalidValue(_)),
        "erro inesperado: {err:?}"
    );
}

#[test]
fn rejects_zero_refresh_hz() {
    let mut cfg = AppConfig::default_starter();
    cfg.thermal.refresh_hz = 0;
    assert_eq!(cfg.validate(), Err(ConfigError::InvalidRefreshHz(0)));

    let parsed = AppConfig::from_toml_str(&toml_with_refresh("0"));
    assert_eq!(parsed, Err(ConfigError::InvalidRefreshHz(0)));
}

#[test]
fn rejects_invalid_refresh_hz_values_in_toml() {
    for bad in ["-1", "\"rapido\""] {
        let err = AppConfig::from_toml_str(&toml_with_refresh(bad))
            .expect_err("refresh_hz inválido deve falhar");
        assert!(
            matches!(err, ConfigError::InvalidToml(_)),
            "refresh_hz={bad} produziu erro inesperado: {err:?}"
        );
    }
}

#[test]
fn rejects_malformed_toml() {
    let err = AppConfig::from_toml_str("[general\nlog_level = 'info'")
        .expect_err("TOML malformado deve falhar");
    assert!(matches!(err, ConfigError::InvalidToml(_)), "erro: {err:?}");
}
