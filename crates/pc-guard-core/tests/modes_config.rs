use pc_guard_core::config::{AppConfig, ConfigError};

#[test]
fn missing_modes_sections_use_kohler_defaults() {
    let cfg = AppConfig::default_starter();
    let mut toml = cfg.to_toml_string().unwrap();
    // Roundtrip already covered elsewhere; aqui garantimos que um TOML antigo
    // sem [modes]/[parsec]/[discord_mute] continua válido.
    toml = toml
        .split("[modes]")
        .next()
        .unwrap()
        .to_string();
    let parsed = AppConfig::from_toml_str(&toml).expect("config antiga deve continuar válida");
    assert!(parsed.modes.enabled);
    assert_eq!(parsed.parsec.mode.height, 1080);
    assert_eq!(parsed.discord_mute.key, "F15");
}

#[test]
fn rejects_blank_parsec_fallback_and_invalid_login_mode() {
    let mut cfg = AppConfig::default_starter();
    cfg.parsec.fallback.width = 0;
    assert!(matches!(cfg.validate(), Err(ConfigError::InvalidValue(_))));

    let mut cfg = AppConfig::default_starter();
    cfg.modes.login_mode = Some("dev-pessoal".into());
    assert!(matches!(cfg.validate(), Err(ConfigError::InvalidValue(_))));
}
