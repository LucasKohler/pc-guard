use pc_guard_core::config::{AppConfig, ConfigError, STARTER_PROFILES};

fn toml_with_refresh(refresh: &str) -> String {
    format!(
        r#"
[general]
log_level = "info"
start_minimized = false

[telegram]
enabled = false
bot_token = ""
chat_id = ""
timeout_secs = 10

[power]
enabled = true
poll_interval_secs = 5
event_ids = [41, 6008]

[thermal]
refresh_hz = {refresh}
high_temp_celsius = 80.0
hysteresis_celsius = 5.0
sustain_secs = 4
cooldown_secs = 20
recovery_enabled = true
fan_zero_rpm_guard_celsius = 55.0
fan_zero_rpm_cycles = 3

[profiles.trabalho]
description = "Trabalho"
monitors = [{{ name = "Principal", width = 2560, height = 1440, refresh_hz = 120 }}]
power_plan = "Equilibrado"
apps = ["outlook"]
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
    for section in ["[general]", "[telegram]", "[power]", "[thermal]", "[profiles."] {
        assert!(toml.contains(section), "seção ausente no TOML: {section}\n{toml}");
    }

    let reparsed = AppConfig::from_toml_str(&toml).expect("reparsear TOML");
    assert_eq!(reparsed, cfg);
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
