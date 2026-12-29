use pc_guard_core::protocol::{IpcCommand, IpcRequest, IpcResponse};
use pc_guard_tray::{
    switch_failure_message, switch_start_message, switch_success_message, ActionOutcome,
    IpcTransport, PollOutcome, TransportError, TrayController,
};
use serde_json::{json, Value};

struct FakeService {
    online: bool,
    status: Option<Value>,
    profiles: Vec<String>,
    received: Vec<IpcCommand>,
}

impl FakeService {
    fn new(status: Value, profiles: &[&str]) -> Self {
        Self::with_status_payload(Some(status), profiles)
    }

    fn with_status_payload(status: Option<Value>, profiles: &[&str]) -> Self {
        Self {
            online: true,
            status,
            profiles: profiles.iter().map(|name| name.to_string()).collect(),
            received: Vec::new(),
        }
    }

    fn commands(&self) -> Vec<IpcCommand> {
        self.received
            .iter()
            .filter(|command| !matches!(command, IpcCommand::GetStatus | IpcCommand::ListProfiles))
            .cloned()
            .collect()
    }
}

impl IpcTransport for FakeService {
    fn send(&mut self, request: IpcRequest) -> Result<IpcResponse, TransportError> {
        if !self.online {
            return Err(TransportError::new("named pipe indisponível"));
        }
        self.received.push(request.command.clone());
        let payload = match &request.command {
            IpcCommand::GetStatus => self.status.clone(),
            IpcCommand::ListProfiles => Some(json!({ "profiles": self.profiles })),
            IpcCommand::ApplyProfile { name, dry_run, .. } => {
                Some(json!({ "profile": name, "dry_run": dry_run }))
            }
            IpcCommand::RevertProfile => Some(json!({})),
            IpcCommand::ReloadConfig => Some(json!({})),
            IpcCommand::SendTestAlert { .. } => Some(json!({})),
            _ => Some(json!({})),
        };
        Ok(IpcResponse::success(&request, payload))
    }
}

fn status(health: &str, cpu: f32, gpu: f32, active: Option<&str>) -> Value {
    json!({
        "status": health,
        "cpu_temp_c": cpu,
        "gpu_temp_c": gpu,
        "active_profile": active,
    })
}

#[test]
fn tooltip_em_estado_ok_mostra_saude_temperaturas_e_perfil_ativo() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(status("ok", 62.5, 55.0, Some("trabalho")), &["trabalho"]);

    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let tooltip = tray.view().tooltip;
    assert!(tooltip.contains("OK"), "tooltip sem saúde OK: {tooltip:?}");
    assert!(tooltip.contains("62.5°C"), "tooltip sem CPU: {tooltip:?}");
    assert!(tooltip.contains("55.0°C"), "tooltip sem GPU: {tooltip:?}");
    assert!(
        tooltip.contains("trabalho"),
        "tooltip sem perfil: {tooltip:?}"
    );
}

#[test]
fn tooltip_em_estado_alerta_mostra_alerta() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(status("warn", 85.0, 55.0, Some("jogo")), &["jogo"]);

    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let tooltip = tray.view().tooltip;
    assert!(
        tooltip.contains("Alerta"),
        "tooltip sem saúde Alerta: {tooltip:?}"
    );
    assert!(tooltip.contains("85.0°C"), "tooltip sem CPU: {tooltip:?}");
    assert!(tooltip.contains("jogo"), "tooltip sem perfil: {tooltip:?}");
    assert!(
        !tooltip.contains("— OK"),
        "alerta não pode aparecer como OK: {tooltip:?}"
    );
}

#[test]
fn tooltip_em_estado_desconectado_mostra_desconectado() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(status("ok", 62.5, 55.0, Some("trabalho")), &["trabalho"]);
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    service.online = false;
    assert_eq!(tray.poll(&mut service), PollOutcome::Disconnected);

    let tooltip = tray.view().tooltip;
    assert!(
        tooltip.contains("Desconectado"),
        "tooltip sem saúde Desconectado: {tooltip:?}"
    );
    assert!(
        !tooltip.contains("OK"),
        "desconectado não pode parecer OK: {tooltip:?}"
    );
}

#[test]
fn menu_perfis_marca_ativo_e_atualiza_quando_lista_ou_ativo_mudam() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 50.0, 45.0, Some("jogo")),
        &["dev-pessoal", "jogo", "trabalho"],
    );

    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);
    let menu = tray.view().menu;
    let names: Vec<&str> = menu
        .profiles
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["dev-pessoal", "jogo", "trabalho"]);
    let checked: Vec<&str> = menu
        .profiles
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(checked, vec!["jogo"]);

    // O daemon troca o perfil ativo e a lista de perfis.
    service.status = Some(status("ok", 50.0, 45.0, Some("trabalho")));
    service.profiles = vec![
        "dev-pessoal".to_string(),
        "parsec".to_string(),
        "trabalho".to_string(),
    ];
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let menu = tray.view().menu;
    let names: Vec<&str> = menu
        .profiles
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["dev-pessoal", "trabalho"]);
    assert_eq!(menu.parsec_status, "Parsec: nenhum convidado");
    let checked: Vec<&str> = menu
        .profiles
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(checked, vec!["trabalho"]);
}

#[test]
fn clicar_em_perfil_dispara_apply_profile_e_marca_novo_ativo() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 50.0, 45.0, Some("trabalho")),
        &["jogo", "trabalho"],
    );
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let item_id = tray
        .view()
        .menu
        .profiles
        .iter()
        .find(|item| item.name == "jogo")
        .expect("item do perfil jogo")
        .id
        .clone();

    let outcome = tray.click(&mut service, &item_id).expect("ação de menu");
    assert_eq!(
        outcome,
        ActionOutcome::CommandSent(IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: false,
            force: false,
        })
    );
    assert_eq!(
        service.commands(),
        vec![IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: false,
            force: false,
        }]
    );

    let view = tray.view();
    let checked: Vec<&str> = view
        .menu
        .profiles
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(checked, vec!["jogo"]);
}

#[test]
fn clicar_em_recarregar_config_dispara_reload_config() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(status("ok", 50.0, 45.0, Some("trabalho")), &["trabalho"]);
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let reload_id = tray.view().menu.reload.id;
    let outcome = tray.click(&mut service, reload_id).expect("ação de menu");
    assert_eq!(
        outcome,
        ActionOutcome::CommandSent(IpcCommand::ReloadConfig)
    );
    assert_eq!(service.commands(), vec![IpcCommand::ReloadConfig]);
}

#[test]
fn clicar_em_reverter_perfil_dispara_revert_profile() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 50.0, 45.0, Some("jogo")),
        &["jogo", "trabalho"],
    );
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let menu = tray.view().menu;
    assert!(
        menu.revert.enabled,
        "reverter deve estar habilitado com perfil ativo"
    );
    let outcome = tray
        .click(&mut service, menu.revert.id)
        .expect("ação de menu");
    assert_eq!(
        outcome,
        ActionOutcome::CommandSent(IpcCommand::RevertProfile)
    );
    assert_eq!(service.commands(), vec![IpcCommand::RevertProfile]);
}

#[test]
fn servico_offline_vira_desconectado_e_reconecta_sozinho_sem_erro_fatal() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 62.5, 55.0, Some("trabalho")),
        &["jogo", "trabalho"],
    );
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);
    assert!(tray.view().tooltip.contains("OK"));

    // Serviço cai: a tray transita para Desconectado, sem panic nem erro fatal.
    service.online = false;
    assert_eq!(tray.poll(&mut service), PollOutcome::Disconnected);
    assert!(tray.view().tooltip.contains("Desconectado"));
    let offline_menu = tray.view().menu;
    assert!(offline_menu.profiles.iter().all(|item| !item.enabled));
    assert!(!offline_menu.reload.enabled);

    // Continua offline: permanece Desconectado e tenta de novo no próximo ciclo.
    assert_eq!(tray.poll(&mut service), PollOutcome::Disconnected);
    assert!(tray.view().tooltip.contains("Desconectado"));

    // Serviço volta: a próxima consulta reconecta automaticamente e restaura o estado.
    service.online = true;
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);
    let tooltip = tray.view().tooltip;
    assert!(
        tooltip.contains("OK"),
        "tooltip após reconexão: {tooltip:?}"
    );
    assert!(
        tooltip.contains("62.5°C"),
        "tooltip após reconexão: {tooltip:?}"
    );
    assert!(
        tooltip.contains("trabalho"),
        "tooltip após reconexão: {tooltip:?}"
    );
    let menu = tray.view().menu;
    assert!(menu.reload.enabled);
    let checked: Vec<&str> = menu
        .profiles
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(checked, vec!["trabalho"]);
}

#[test]
fn perfis_com_espaco_preservam_ids_distintos_e_clique_seleciona_nome_exato() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(status("ok", 50.0, 45.0, Some("jogo ")), &["jogo", "jogo "]);
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let view = tray.view();
    let names: Vec<&str> = view
        .menu
        .profiles
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["jogo", "jogo "]);
    let ids: Vec<&str> = view
        .menu
        .profiles
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(ids, vec!["profile:jogo", "profile:jogo "]);
    let checked: Vec<&str> = view
        .menu
        .profiles
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(checked, vec!["jogo "]);

    let outcome = tray
        .click(&mut service, "profile:jogo ")
        .expect("ação de menu");
    assert_eq!(
        outcome,
        ActionOutcome::CommandSent(IpcCommand::ApplyProfile {
            name: "jogo ".to_string(),
            dry_run: false,
            force: false,
        })
    );
    let outcome = tray
        .click(&mut service, "profile:jogo")
        .expect("ação de menu");
    assert_eq!(
        outcome,
        ActionOutcome::CommandSent(IpcCommand::ApplyProfile {
            name: "jogo".to_string(),
            dry_run: false,
            force: false,
        })
    );
    assert_eq!(
        service.commands(),
        vec![
            IpcCommand::ApplyProfile {
                name: "jogo ".to_string(),
                dry_run: false,
                force: false,
            },
            IpcCommand::ApplyProfile {
                name: "jogo".to_string(),
                dry_run: false,
                force: false,
            },
        ]
    );
}

#[test]
fn get_status_sem_payload_transita_para_desconectado_com_acoes_desabilitadas() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 50.0, 45.0, Some("jogo")),
        &["jogo", "trabalho"],
    );
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    service.status = None;
    service.received.clear();
    assert_eq!(tray.poll(&mut service), PollOutcome::Disconnected);

    let view = tray.view();
    assert!(
        view.tooltip.contains("Desconectado"),
        "tooltip deveria indicar desconectado: {:?}",
        view.tooltip
    );
    assert!(
        !view.menu.reload.enabled,
        "recarregar deveria estar desabilitado"
    );
    assert!(
        !view.menu.revert.enabled,
        "reverter deveria estar desabilitado"
    );
    assert_eq!(view.menu.profiles.len(), 2);
    assert!(view.menu.profiles.iter().all(|item| !item.enabled));
    assert_eq!(service.received, vec![IpcCommand::GetStatus]);
}

#[test]
fn get_status_sem_campo_de_saude_transita_para_desconectado_com_acoes_desabilitadas() {
    let mut tray = TrayController::new();
    let mut service = FakeService::new(
        status("ok", 50.0, 45.0, Some("jogo")),
        &["jogo", "trabalho"],
    );
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    service.status = Some(json!({"cpu_temp_c": 50.0, "gpu_temp_c": 45.0}));
    service.received.clear();
    assert_eq!(tray.poll(&mut service), PollOutcome::Disconnected);

    let view = tray.view();
    assert!(
        view.tooltip.contains("Desconectado"),
        "tooltip deveria indicar desconectado: {:?}",
        view.tooltip
    );
    assert!(
        !view.menu.reload.enabled,
        "recarregar deveria estar desabilitado"
    );
    assert!(
        !view.menu.revert.enabled,
        "reverter deveria estar desabilitado"
    );
    assert_eq!(view.menu.profiles.len(), 2);
    assert!(view.menu.profiles.iter().all(|item| !item.enabled));
    assert_eq!(service.received, vec![IpcCommand::GetStatus]);
}

#[test]
fn parsec_nao_aparece_como_perfil_e_vira_linha_de_status() {
    let mut tray = TrayController::new();
    let mut payload = status("ok", 50.0, 45.0, Some("jogo"));
    payload["parsec_guests"] = json!(["Ana"]);
    let mut service = FakeService::new(payload, &["jogo", "parsec", "trabalho"]);
    assert_eq!(tray.poll(&mut service), PollOutcome::Refreshed);

    let menu = tray.view().menu;
    let names: Vec<&str> = menu
        .profiles
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["jogo", "trabalho"]);
    assert_eq!(menu.parsec_status, "Parsec: convidado conectado");
    assert!(tray.view().tooltip.contains("Parsec: convidado conectado"));
}

#[test]
fn mensagens_de_troca_de_modo_ficam_em_pt_br() {
    assert_eq!(switch_start_message("jogo"), "Aplicando modo jogo...");
    assert_eq!(switch_success_message("jogo"), "Modo jogo ativo");
    assert_eq!(switch_success_message("trabalho"), "Modo trabalho ativo");
    assert!(switch_failure_message("jogo", "timeout").contains("Falha ao aplicar modo jogo"));
}
