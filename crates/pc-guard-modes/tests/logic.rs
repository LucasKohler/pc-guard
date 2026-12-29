use std::time::{Duration, Instant};

use pc_guard_core::modes::{DisplayModeConfig, ModesConfig, PieceConfig, PieceKind};
use pc_guard_core::AppConfig;
use pc_guard_modes::{
    descendants, evaluate_mic_usage, glob_match, guests_from_log_files, guests_from_log_texts,
    is_parsec_resolution, matching_pids, parse_parsec_line, preserved_pids, refresh_compatible,
    restore_mode, DisplaySample, MicAppMatch, MicKeyState, ParsecLogCursor, ParsecLogEvent,
    ParsecWatchState, ParsecWatchTick, ProcessSnapshot,
};

fn proc(
    pid: u32,
    parent: u32,
    name: &str,
    path: Option<&str>,
    cmd: Option<&str>,
) -> ProcessSnapshot {
    ProcessSnapshot {
        pid,
        parent_pid: parent,
        name: name.to_string(),
        path: path.map(str::to_string),
        command_line: cmd.map(str::to_string),
    }
}

#[test]
fn glob_and_piece_matching_respects_path_except_and_command_line() {
    assert!(glob_match(
        "*qmd*mcp --http*",
        r#"C:\qmd\qmd.exe mcp --http"#
    ));
    assert!(!glob_match("*qmd*mcp --http*", "other"));

    let piece = PieceConfig {
        id: "codex-cli".into(),
        name: "Codex CLI".into(),
        kind: PieceKind::App,
        enabled: true,
        relaunch: false,
        launch_always: false,
        launch_only: false,
        close_last: false,
        processes: vec![],
        path_contains: vec![
            r"\AppData\Local\Programs\OpenAI\Codex\".into(),
            r"\.codex\".into(),
        ],
        path_except: vec![r"\extension-host\".into()],
        command_line: None,
        aumid: None,
        exe: None,
        task: None,
    };
    let processes = vec![
        proc(
            10,
            1,
            "codex.exe",
            Some(r"C:\Users\lucas\AppData\Local\Programs\OpenAI\Codex\codex.exe"),
            None,
        ),
        proc(
            11,
            1,
            "codex.exe",
            Some(r"C:\Users\lucas\.codex\extension-host\codex.exe"),
            None,
        ),
    ];
    assert_eq!(matching_pids(&piece, &processes), vec![10]);
}

#[test]
fn preserve_children_of_openbot_keeps_codex_spawned_by_openbot() {
    let mut config = ModesConfig::kohler_defaults();
    config.preserve_children_of = vec!["openbot".into(), "claude".into()];
    let processes = vec![
        proc(100, 1, "OpenBot.exe", Some(r"C:\OpenBot\OpenBot.exe"), None),
        proc(
            200,
            100,
            "codex.exe",
            Some(r"C:\Users\lucas\AppData\Local\Programs\OpenAI\Codex\codex.exe"),
            None,
        ),
        proc(
            300,
            1,
            "codex.exe",
            Some(r"C:\Users\lucas\AppData\Local\Programs\OpenAI\Codex\codex.exe"),
            None,
        ),
        proc(400, 200, "node.exe", Some(r"C:\node\node.exe"), None),
    ];
    let preserved = preserved_pids(&config, &processes);
    assert!(preserved.contains(&100));
    assert!(preserved.contains(&200));
    assert!(preserved.contains(&400));
    assert!(!preserved.contains(&300));
    assert_eq!(descendants(&[100], &processes), vec![200, 400]);
}

#[test]
fn parsec_log_parser_tracks_connect_disconnect_and_rotation() {
    assert_eq!(
        parse_parsec_line("[2026-01-01 10:00:00] [I] Namorada connected."),
        Some(ParsecLogEvent::Connected {
            guest: "Namorada".into()
        })
    );
    assert_eq!(
        parse_parsec_line("[2026-01-01 10:05:00] [I] Namorada disconnected."),
        Some(ParsecLogEvent::Disconnected {
            guest: "Namorada".into()
        })
    );
    assert!(parse_parsec_line("linha irrelevante").is_none());

    let mut cursor = ParsecLogCursor::default();
    let events = cursor.ingest(
        80,
        "[t] [I] Ana connected.\n[t] [I] Ana disconnected.\npartial",
    );
    assert_eq!(events.len(), 2);
    let rotated = cursor.ingest(10, "[t] [I] Bia connected.\n");
    assert_eq!(
        rotated,
        vec![ParsecLogEvent::Connected {
            guest: "Bia".into()
        }]
    );
}

#[test]
fn parsec_state_machine_waits_grace_period_after_last_guest() {
    let mut watch = ParsecWatchState::new(Duration::from_secs(15));
    watch.prime_from_events([]);
    let t0 = Instant::now();
    watch.apply_event(ParsecLogEvent::Connected {
        guest: "Ana".into(),
    });
    assert_eq!(watch.tick(t0), ParsecWatchTick::EnterParsec);
    watch.apply_event(ParsecLogEvent::Disconnected {
        guest: "Ana".into(),
    });
    assert_eq!(watch.tick(t0), ParsecWatchTick::None);
    assert_eq!(
        watch.tick(t0 + Duration::from_secs(14)),
        ParsecWatchTick::None
    );
    assert_eq!(
        watch.tick(t0 + Duration::from_secs(15)),
        ParsecWatchTick::LeaveParsec
    );
}

#[test]
fn parsec_initial_scan_does_not_switch_display() {
    let mut watch = ParsecWatchState::new(Duration::from_secs(15));
    watch.prime_from_events([ParsecLogEvent::Connected {
        guest: "Ana".into(),
    }]);
    assert_eq!(watch.tick(Instant::now()), ParsecWatchTick::None);
}

#[test]
fn parsec_guest_scan_reads_rotated_log_and_current_log() {
    let guests = guests_from_log_texts([
        "[t] [I] Ana connected.\n",
        "[t] [I] Bia connected.\n[t] [I] Bia disconnected.\n",
    ]);
    assert_eq!(guests, vec!["Ana".to_string()]);

    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.txt");
    std::fs::write(dir.path().join("log.txt.1"), "[t] [I] Ana connected.\n").unwrap();
    std::fs::write(&log, "[t] [I] host ready.\n").unwrap();
    assert_eq!(guests_from_log_files(&log), vec!["Ana".to_string()]);

    std::fs::write(&log, "[t] [I] Ana disconnected.\n").unwrap();
    assert!(guests_from_log_files(&log).is_empty());
}

#[test]
fn display_matching_treats_59_and_60_as_parsec_and_rejects_blank_saved_mode() {
    let parsec = DisplayModeConfig {
        width: 1920,
        height: 1080,
        refresh_hz: 60,
    };
    let fallback = DisplayModeConfig {
        width: 2560,
        height: 1440,
        refresh_hz: 165,
    };
    let current_59 = DisplaySample {
        device: r"\\.\DISPLAY1".into(),
        width: 1920,
        height: 1080,
        refresh_hz: 59,
    };
    assert!(is_parsec_resolution(&current_59, &parsec));
    assert!(refresh_compatible(60, 59));
    assert!(refresh_compatible(60, 60));
    assert!(!refresh_compatible(165, 60));

    let blank = DisplaySample {
        device: r"\\.\DISPLAY1".into(),
        width: 0,
        height: 0,
        refresh_hz: 0,
    };
    let restored = restore_mode(Some(&blank), &parsec, &fallback, r"\\.\DISPLAY1");
    assert_eq!(restored.width, 2560);
    assert_eq!(restored.height, 1440);
    assert_eq!(restored.refresh_hz, 165);

    let saved_parsec = DisplaySample {
        device: r"\\.\DISPLAY1".into(),
        width: 1920,
        height: 1080,
        refresh_hz: 60,
    };
    let restored = restore_mode(Some(&saved_parsec), &parsec, &fallback, r"\\.\DISPLAY1");
    assert_eq!(restored.refresh_hz, 165);

    let saved_qhd = DisplaySample {
        device: r"\\.\DISPLAY1".into(),
        width: 2560,
        height: 1440,
        refresh_hz: 144,
    };
    let restored = restore_mode(Some(&saved_qhd), &parsec, &fallback, r"\\.\DISPLAY1");
    assert_eq!(restored.refresh_hz, 144);
}

#[test]
fn microphone_evaluator_requires_start_without_stop_after_boot_and_open_app() {
    let matches = vec![MicAppMatch {
        name: "Orca".into(),
        key_name: r"C:#Users#lucas#AppData#Local#Programs#orca#Orca.exe".into(),
        packaged: false,
    }];
    let boot = 1_000;
    let open = vec![r"C:\Users\lucas\AppData\Local\Programs\orca\Orca.exe".into()];

    let in_use = MicKeyState {
        key_name: matches[0].key_name.clone(),
        packaged: false,
        last_start: Some(2_000),
        last_stop: Some(0),
    };
    assert_eq!(
        evaluate_mic_usage(&matches, &[in_use], boot, &open),
        vec!["Orca".to_string()]
    );

    let stopped = MicKeyState {
        key_name: matches[0].key_name.clone(),
        packaged: false,
        last_start: Some(2_000),
        last_stop: Some(3_000),
    };
    assert!(evaluate_mic_usage(&matches, &[stopped], boot, &open).is_empty());

    let before_boot = MicKeyState {
        key_name: matches[0].key_name.clone(),
        packaged: false,
        last_start: Some(10),
        last_stop: None,
    };
    assert!(evaluate_mic_usage(&matches, &[before_boot], boot, &open).is_empty());

    let closed = MicKeyState {
        key_name: matches[0].key_name.clone(),
        packaged: false,
        last_start: Some(2_000),
        last_stop: None,
    };
    assert!(evaluate_mic_usage(&matches, &[closed], boot, &[]).is_empty());
}

#[test]
fn starter_config_has_trabalho_and_jogo_without_forced_power_or_monitor() {
    let cfg = AppConfig::default_starter();
    assert!(cfg.validate().is_ok());
    assert_eq!(cfg.profiles.len(), 2);
    assert!(!cfg.profiles.contains_key("parsec"));
    assert!(cfg.profiles["trabalho"].power_plan.is_none());
    assert!(cfg.profiles["trabalho"].displays.is_empty());
    assert!(cfg.profiles["jogo"].power_plan.is_none());
    assert!(cfg.profiles["jogo"].displays.is_empty());
    assert!(cfg.modes.enabled);
    assert_eq!(cfg.modes.login_mode.as_deref(), Some("jogo"));
    assert!(cfg.modes.pieces.iter().any(|piece| piece.id == "orca"));
    assert!(!cfg
        .modes
        .pieces
        .iter()
        .any(|piece| piece.id == "mudo-discord"));
    assert_eq!(cfg.parsec.mode.width, 1920);
    assert_eq!(cfg.parsec.fallback.refresh_hz, 165);
    assert_eq!(cfg.discord_mute.key, "F15");
    assert_eq!(cfg.discord_mute.poll_interval_ms, 250);

    let toml = cfg.to_toml_string().unwrap();
    let reparsed = AppConfig::from_toml_str(&toml).unwrap();
    assert_eq!(reparsed, cfg);
}
