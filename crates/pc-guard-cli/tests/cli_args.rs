use std::process::Command;

fn pc_guard() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pc-guard"))
}

#[test]
fn help_lists_all_commands_subcommands_and_global_options() {
    let out = pc_guard().arg("--help").output().expect("executar --help");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for expected in [
        "status",
        "profile",
        "config",
        "test-alert",
        "service",
        "--pipe",
        "--config",
    ] {
        assert!(
            stdout.contains(expected),
            "ajuda sem '{expected}':\n{stdout}"
        );
    }

    for (args, expected) in [
        (vec!["profile", "--help"], vec!["list", "apply", "revert"]),
        (
            vec!["profile", "apply", "--help"],
            vec!["--dry-run", "--force", "NAME"],
        ),
        (vec!["config", "--help"], vec!["init", "validate", "reload"]),
        (
            vec!["service", "--help"],
            vec!["install", "uninstall", "status"],
        ),
        (vec!["test-alert", "--help"], vec!["--message"]),
    ] {
        let out = pc_guard().args(&args).output().expect("executar ajuda");
        assert!(
            out.status.success(),
            "{args:?} stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        for needle in expected {
            assert!(
                text.contains(needle),
                "ajuda {args:?} sem '{needle}':\n{text}"
            );
        }
    }
}

#[test]
fn invalid_arguments_exit_with_clap_usage_error() {
    let out = pc_guard()
        .args(["profile", "apply"])
        .output()
        .expect("executar profile apply sem nome");
    assert_eq!(
        out.status.code(),
        Some(2),
        "clap deve retornar código 2; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("NAME") || stderr.contains("required") || stderr.contains("obrigat"),
        "erro de argumento obrigatório ausente: {stderr}"
    );

    let out = pc_guard()
        .args(["profile", "subcomando-invalido"])
        .output()
        .expect("executar subcomando inválido");
    assert_eq!(
        out.status.code(),
        Some(2),
        "clap deve retornar código 2; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unrecognized") || stderr.contains("subcommand"),
        "erro de subcomando inválido ausente: {stderr}"
    );
}
