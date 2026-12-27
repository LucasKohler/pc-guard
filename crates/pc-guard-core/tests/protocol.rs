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
        },
        IpcCommand::RevertProfile,
        IpcCommand::ReloadConfig,
        IpcCommand::SendTestAlert {
            message: "olá".to_string(),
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
fn ipc_request_json_shape_is_tagged_by_kind() {
    let request = IpcRequest::new(
        "abc",
        IpcCommand::ApplyProfile {
            name: "dev-pessoal".to_string(),
            dry_run: false,
        },
    );
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["version"], 1);
    assert_eq!(value["id"], "abc");
    assert_eq!(value["command"]["kind"], "apply_profile");
    assert_eq!(value["command"]["name"], "dev-pessoal");
    assert_eq!(value["command"]["dry_run"], false);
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
    let unknown = r#"{"version":1,"id":"x","command":{"kind":"explodir"}}"#;
    assert!(serde_json::from_str::<IpcRequest>(unknown).is_err());
    assert!(serde_json::from_str::<IpcRequest>("{isto não é json").is_err());
}
