use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse, IPC_VERSION};
use serde_json::json;

#[test]
fn ipc_request_roundtrips_all_commands() {
    let commands = vec![
        IpcCommand::GetStatus,
        IpcCommand::ListProfiles,
        IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: true,
            force: false,
        },
        IpcCommand::RevertProfile,
        IpcCommand::ReloadConfig,
        IpcCommand::SendTestAlert {
            message: Some("olá".to_string()),
        },
        IpcCommand::SendTestAlert { message: None },
        IpcCommand::SessionHello,
        IpcCommand::SessionPoll,
        IpcCommand::GetGameWarnings,
        IpcCommand::EnsureLogin,
        IpcCommand::RecordDiscordMuteKey,
        IpcCommand::SetDiscordMutePaused { paused: true },
        IpcCommand::ReportParsec {
            guests: vec!["Ana".into()],
        },
    ];

    for command in commands {
        let request = IpcRequest::new("req-1", command);
        assert_eq!(request.version, IPC_VERSION);
        let line = serde_json::to_string(&request).unwrap();
        assert!(!line.contains('\n'));
        let decoded: IpcRequest = serde_json::from_str(&line).unwrap();
        assert_eq!(decoded, request);
    }
}

#[test]
fn ipc_request_json_shape_is_tagged_by_type() {
    let request = IpcRequest::new(
        "abc",
        IpcCommand::ApplyProfile {
            name: "dev-pessoal".to_string(),
            dry_run: false,
            force: false,
        },
    );
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["version"], 1);
    assert_eq!(value["id"], "abc");
    assert_eq!(value["command"]["type"], "apply_profile");
    assert_eq!(value["command"]["name"], "dev-pessoal");
    assert_eq!(value["command"]["dry_run"], false);
    assert_eq!(value["command"]["force"], false);
    assert!(value["command"].get("kind").is_none());

    let old_tag: Result<IpcRequest, _> = serde_json::from_str(
        r#"{"version":1,"id":"abc","command":{"kind":"get_status"}}"#,
    );
    assert!(old_tag.is_err(), "tag kind antigo não deve ser aceito");
}

#[test]
fn send_test_alert_accepts_omitted_message() {
    let decoded: IpcRequest = serde_json::from_str(
        r#"{"version":1,"id":"alerta-1","command":{"type":"send_test_alert"}}"#,
    )
    .unwrap();
    assert_eq!(
        decoded.command,
        IpcCommand::SendTestAlert { message: None }
    );

    let with_message: IpcRequest = serde_json::from_str(
        r#"{"version":1,"id":"alerta-2","command":{"type":"send_test_alert","message":"oi"}}"#,
    )
    .unwrap();
    assert_eq!(
        with_message.command,
        IpcCommand::SendTestAlert {
            message: Some("oi".to_string())
        }
    );
}

#[test]
fn ipc_response_success_and_error_roundtrip() {
    let request = IpcRequest::new("resp-1", IpcCommand::GetStatus);

    let ok = IpcResponse::success(&request, Some(json!({"temps": [50, 60]})));
    assert_eq!(ok.version, IPC_VERSION);
    assert_eq!(ok.id, "resp-1");
    assert!(ok.ok);
    assert_eq!(ok.payload, Some(json!({"temps": [50, 60]})));
    assert!(ok.error.is_none());

    let decoded: IpcResponse =
        serde_json::from_str(&serde_json::to_string(&ok).unwrap()).unwrap();
    assert_eq!(decoded, ok);

    let err = IpcResponse::error(&request, "perfil inexistente");
    assert!(!err.ok);
    assert!(err.payload.is_none());
    assert_eq!(err.error.as_deref(), Some("perfil inexistente"));
    let value = serde_json::to_value(&err).unwrap();
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"], "perfil inexistente");
}

#[test]
fn unknown_command_and_malformed_json_are_rejected_by_serde() {
    let unknown = r#"{"version":1,"id":"x","command":{"type":"explodir"}}"#;
    assert!(serde_json::from_str::<IpcRequest>(unknown).is_err());
    assert!(serde_json::from_str::<IpcRequest>("{isto não é json").is_err());
}
