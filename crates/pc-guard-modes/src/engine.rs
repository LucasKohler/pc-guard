use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use pc_guard_core::modes::{ModesConfig, PieceConfig, PieceKind};
use pc_guard_core::state::{OrcaResumeAgent, State};
use serde::{Deserialize, Serialize};

use crate::matcher::{
    descendants, piece_pids_excluding_preserved, preserved_pids, ProcessSnapshot,
};

pub type ProcessInfo = ProcessSnapshot;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeOutcome {
    pub dry_run: bool,
    pub actions: Vec<String>,
    pub warnings: Vec<String>,
    pub closed: Vec<String>,
    pub message: String,
}

pub trait ModeHost {
    fn snapshot_processes(&mut self) -> Result<Vec<ProcessInfo>>;
    fn close_main_windows(&mut self, pids: &[u32]) -> Result<()>;
    fn kill_processes(&mut self, pids: &[u32]) -> Result<()>;
    fn process_alive(&mut self, pid: u32) -> bool;
    fn launch_piece(&mut self, piece: &PieceConfig) -> Result<()>;
    fn docker_cli_available(&mut self) -> bool;
    fn docker_running(&mut self) -> bool;
    fn hindsight_healthy(&mut self, health_url: &str) -> bool;
    fn docker_compose_stop(&mut self, compose: &str) -> Result<()>;
    fn docker_compose_up(&mut self, compose: &str) -> Result<()>;
    fn docker_desktop_stop(&mut self) -> Result<()>;
    fn docker_desktop_start(&mut self) -> Result<()>;
    fn docker_info_ok(&mut self) -> bool;
    fn leftover_docker_pids(&mut self) -> Result<Vec<u32>>;
    fn wsl_shutdown(&mut self) -> Result<()>;
    fn vmmem_running(&mut self) -> bool;
    fn stop_scheduled_task(&mut self, task: &str) -> Result<()>;
    fn start_scheduled_task(&mut self, task: &str) -> Result<()>;
    fn scheduled_task_enabled(&mut self, task: &str) -> Result<Option<bool>>;
    fn set_scheduled_task_enabled(&mut self, task: &str, enabled: bool) -> Result<()>;
    fn windows_game_mode(&mut self) -> Result<bool>;
    fn set_windows_game_mode(&mut self, enabled: bool) -> Result<()>;
    fn orca_available(&mut self) -> bool;
    fn orca_agents_in_states(&mut self, states: &[&str]) -> Result<Vec<OrcaResumeAgent>>;
    fn orca_runtime_reachable(&mut self) -> bool;
    fn orca_send(&mut self, session_id: &str, message: &str) -> Result<bool>;
    fn orca_run_automation(&mut self, id: &str) -> Result<bool>;
    fn process_orca_running(&mut self) -> bool;
    fn opencode_run_workers(&mut self) -> Result<usize>;
    fn notify_openbot(&mut self, cli: &str, agent: &str, task: &str) -> Result<OpenBotNotify>;
    fn node_available(&mut self) -> bool;
    fn path_exists(&self, path: &str) -> bool;
    fn sleep(&mut self, duration: Duration);
    fn now(&self) -> Instant;
    fn log(&mut self, message: &str);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenBotNotify {
    Delivered { delivery_id: Option<String> },
    Unreachable,
    Failed { code: i32, detail: String },
    Timeout,
}

pub struct ModeEngine<'a, H: ModeHost> {
    config: &'a ModesConfig,
    host: &'a mut H,
    self_pid: u32,
}

impl<'a, H: ModeHost> ModeEngine<'a, H> {
    pub fn new(config: &'a ModesConfig, host: &'a mut H, self_pid: u32) -> Self {
        Self {
            config,
            host,
            self_pid,
        }
    }

    pub fn game_warnings(&mut self) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        if self.host.orca_available() {
            let mut count = 0usize;
            for state in ["working", "blocked", "waiting"] {
                count += self.host.orca_agents_in_states(&[state])?.len();
            }
            if count > 0 {
                warnings.push(format!(
                    "{count} agente(s) do Orca trabalhando ou esperando resposta"
                ));
            }
        }
        let workers = self.host.opencode_run_workers()?;
        if workers > 0 {
            warnings.push(format!("{workers} worker(s) 'opencode run' rodando"));
        }
        Ok(warnings)
    }

    pub fn enter_game(
        &mut self,
        state: &mut State,
        force: bool,
        dry_run: bool,
    ) -> Result<ModeOutcome> {
        let warnings = self.game_warnings()?;
        if !force && !warnings.is_empty() {
            return Ok(ModeOutcome {
                dry_run,
                actions: Vec::new(),
                warnings: warnings.clone(),
                closed: Vec::new(),
                message: format!(
                    "nada foi feito; use --force para entrar mesmo assim: {}",
                    warnings.join("; ")
                ),
            });
        }

        let mut outcome = ModeOutcome {
            dry_run,
            warnings,
            ..ModeOutcome::default()
        };
        self.step(state, "Anotando os agentes do Orca para retomar depois...");
        self.record_orca_agents(state, dry_run)?;
        self.step(state, "Avisando o Chief of Staff do OpenBot...");
        let notified_at = self.notify_openbot(dry_run, &mut outcome)?;
        self.step(state, "Fechando os apps...");

        let apps: Vec<PieceConfig> = self
            .config
            .enabled_pieces()
            .filter(|piece| piece.kind == PieceKind::App && !piece.launch_only)
            .cloned()
            .collect();
        let last: Vec<PieceConfig> = apps
            .iter()
            .filter(|piece| piece.close_last)
            .cloned()
            .collect();
        let first: Vec<PieceConfig> = apps
            .iter()
            .filter(|piece| !piece.close_last)
            .cloned()
            .collect();
        let mut closed = self.close_pieces(&first, dry_run, &mut outcome)?;

        for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
            match piece.kind {
                PieceKind::Docker => {
                    self.step(state, "Desligando Docker, Hindsight e WSL...");
                    self.stop_docker(dry_run, &mut outcome)?;
                }
                PieceKind::Task => {
                    self.step(state, &format!("Desligando {}...", piece.display_name()));
                    self.stop_task(&piece, dry_run, &mut outcome)?;
                }
                PieceKind::Schedule => {
                    self.set_schedule(&piece, false, dry_run, &mut outcome)?;
                }
                PieceKind::WindowsGameMode => {
                    self.set_game_mode(&piece, true, dry_run, &mut outcome)?;
                }
                PieceKind::App => {}
            }
        }

        if !last.is_empty() {
            if let Some(started) = notified_at {
                let wait = self.config.openbot.wait_secs;
                let elapsed = self.host.now().saturating_duration_since(started).as_secs();
                if elapsed < wait {
                    let remain = wait - elapsed;
                    self.step(
                        state,
                        &format!(
                            "Esperando {remain} s para os agentes do OpenBot fecharem os navegadores..."
                        ),
                    );
                    if !dry_run {
                        self.host.sleep(Duration::from_secs(remain));
                    }
                }
            }
            self.step(
                state,
                &format!(
                    "Fechando {}...",
                    last.iter()
                        .map(|piece| piece.display_name())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
            closed.extend(self.close_pieces(&last, dry_run, &mut outcome)?);
            closed.extend(self.close_pieces(&first, dry_run, &mut outcome)?);
        }

        if !dry_run {
            self.host.sleep(Duration::from_secs(3));
            let mut unique: HashSet<String> = state.closed_pieces.iter().cloned().collect();
            unique.extend(closed.iter().cloned());
            state.closed_pieces = unique.into_iter().collect();
            state.closed_pieces.sort();
            state.active_profile = Some("jogo".to_string());
        }
        outcome.closed = closed;
        outcome.message = "Modo jogo ativo.".to_string();
        outcome.actions.push(outcome.message.clone());
        Ok(outcome)
    }

    pub fn enter_work(
        &mut self,
        state: &mut State,
        dry_run: bool,
        relaunch_apps: bool,
    ) -> Result<ModeOutcome> {
        let mut outcome = ModeOutcome {
            dry_run,
            ..ModeOutcome::default()
        };
        for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
            match piece.kind {
                PieceKind::Docker => {
                    self.step(state, "Ligando Docker e Hindsight (1 a 2 min)...");
                    self.start_docker(dry_run, &mut outcome)?;
                }
                PieceKind::Task => {
                    self.step(state, &format!("Ligando {}...", piece.display_name()));
                    self.start_task(&piece, dry_run, &mut outcome)?;
                }
                PieceKind::Schedule => {
                    self.set_schedule(&piece, true, dry_run, &mut outcome)?;
                }
                PieceKind::WindowsGameMode => {
                    self.set_game_mode(&piece, false, dry_run, &mut outcome)?;
                }
                PieceKind::App => {}
            }
        }

        if relaunch_apps {
            self.step(state, "Reabrindo os apps...");
            for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
                if piece.kind != PieceKind::App || !piece.relaunch {
                    continue;
                }
                let was_closed = state.closed_pieces.iter().any(|id| id == &piece.id);
                if was_closed || piece.launch_always {
                    self.launch_piece(&piece, dry_run, &mut outcome)?;
                }
            }
            if !dry_run {
                state.closed_pieces.clear();
            }
        }

        if state.orca_resume.iter().any(|agent| !agent.id.is_empty()) {
            self.step(state, "Retomando os agentes do Orca...");
            self.resume_orca(state, dry_run, &mut outcome)?;
        }
        self.step(state, "Pedindo o resumo da Fábrica...");
        self.fabrica_summary(dry_run, &mut outcome)?;

        if !dry_run {
            state.active_profile = Some("trabalho".to_string());
        }
        let healthy = dry_run || self.host.hindsight_healthy(&self.config.hindsight.health);
        outcome.message = if healthy {
            "Modo trabalho ativo: Hindsight no ar, QMD ligado.".to_string()
        } else {
            "Modo trabalho ativo, mas o Hindsight não respondeu. Veja o log.".to_string()
        };
        outcome.actions.push(outcome.message.clone());
        Ok(outcome)
    }

    pub fn ensure_login(&mut self, state: &mut State, dry_run: bool) -> Result<ModeOutcome> {
        if self.config.login_mode.as_deref() == Some("jogo")
            && state.active_profile.as_deref() != Some("jogo")
        {
            self.host
                .log("login: modoNoLogin = jogo; começando no modo jogo");
            for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
                if piece.kind == PieceKind::Schedule {
                    self.set_schedule(&piece, false, dry_run, &mut ModeOutcome::default())?;
                }
            }
            if !dry_run {
                state.active_profile = Some("jogo".to_string());
            }
        }

        if state.active_profile.as_deref() == Some("jogo") {
            self.step(
                state,
                "Login no modo jogo: fechando o que abriu com o Windows...",
            );
            let mut closed = Vec::new();
            let deadline =
                self.host.now() + Duration::from_secs(self.config.login_sweep_secs.max(1));
            loop {
                let processes = self.host.snapshot_processes()?;
                let open_apps: Vec<PieceConfig> = self
                    .config
                    .enabled_pieces()
                    .filter(|piece| piece.kind == PieceKind::App && !piece.launch_only)
                    .filter(|piece| {
                        !piece_pids_excluding_preserved(
                            piece,
                            self.config,
                            &processes,
                            self.self_pid,
                        )
                        .is_empty()
                    })
                    .cloned()
                    .collect();
                if !open_apps.is_empty() {
                    closed.extend(self.close_pieces(
                        &open_apps,
                        dry_run,
                        &mut ModeOutcome::default(),
                    )?);
                }
                let docker_piece = self
                    .config
                    .enabled_pieces()
                    .any(|piece| piece.kind == PieceKind::Docker);
                if docker_piece && self.host.docker_cli_available() {
                    let leftover = self.host.leftover_docker_pids()?;
                    if !leftover.is_empty() || self.host.docker_running() {
                        self.stop_docker(dry_run, &mut ModeOutcome::default())?;
                    }
                }
                for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
                    if piece.kind == PieceKind::Task {
                        let processes = self.host.snapshot_processes()?;
                        if !piece_pids_excluding_preserved(
                            &piece,
                            self.config,
                            &processes,
                            self.self_pid,
                        )
                        .is_empty()
                        {
                            self.stop_task(&piece, dry_run, &mut ModeOutcome::default())?;
                        }
                    }
                }
                if dry_run || self.host.now() >= deadline {
                    break;
                }
                self.host.sleep(Duration::from_secs(15));
            }
            for piece in self.config.enabled_pieces().cloned().collect::<Vec<_>>() {
                if piece.kind == PieceKind::WindowsGameMode {
                    self.set_game_mode(&piece, true, dry_run, &mut ModeOutcome::default())?;
                }
            }
            if !dry_run {
                let mut unique: HashSet<String> = state.closed_pieces.iter().cloned().collect();
                unique.extend(closed.iter().cloned());
                state.closed_pieces = unique.into_iter().collect();
                state.closed_pieces.sort();
            }
            Ok(ModeOutcome {
                dry_run,
                closed,
                message: "Modo jogo mantido após o login.".to_string(),
                actions: vec!["login: modo jogo mantido".to_string()],
                warnings: Vec::new(),
            })
        } else {
            self.enter_work(state, dry_run, false)
        }
    }

    fn step(&mut self, state: &mut State, text: &str) {
        state.busy_step = text.to_string();
        self.host.log(text);
    }

    fn record_orca_agents(&mut self, state: &mut State, dry_run: bool) -> Result<()> {
        if !self.host.orca_available() {
            return Ok(());
        }
        let agents = self.host.orca_agents_in_states(&["working"])?;
        if agents.is_empty() {
            self.host
                .log("orca: nenhum agente trabalhando para retomar depois");
            return Ok(());
        }
        if !dry_run {
            let mut merged = state.orca_resume.clone();
            for agent in agents {
                if !merged.iter().any(|existing| existing.id == agent.id) {
                    self.host.log(&format!(
                        "orca: anotado para retomar: {} em {} ({})",
                        agent.agent, agent.workspace, agent.title
                    ));
                    merged.push(agent);
                }
            }
            state.orca_resume = merged;
            state.orca_closed_at = Some(chrono::Local::now().format("%H:%M").to_string());
        }
        Ok(())
    }

    fn notify_openbot(
        &mut self,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<Option<Instant>> {
        let openbot = &self.config.openbot;
        if !openbot.enabled {
            self.host.log("openbot: aviso desativado no config");
            return Ok(None);
        }
        if openbot.cli.trim().is_empty()
            || openbot.agent.trim().is_empty()
            || openbot.task.trim().is_empty()
        {
            self.host.log("openbot: cli/agente/tarefa vazios no config");
            return Ok(None);
        }
        if openbot.task.trim() == "-" {
            self.host
                .log("openbot: tarefa '-' não é aceita (o CLI leria a entrada padrão); seguindo sem avisar");
            return Ok(None);
        }
        if !self.host.path_exists(&openbot.cli) {
            self.host
                .log(&format!("openbot: CLI não encontrada ({})", openbot.cli));
            return Ok(None);
        }
        if !self.host.node_available() {
            self.host
                .log("openbot: node não encontrado; seguindo sem avisar");
            return Ok(None);
        }
        outcome.actions.push(format!(
            "openbot: pedindo ao {} que avise os agentes para fecharem os navegadores",
            openbot.agent
        ));
        if dry_run {
            return Ok(None);
        }
        match self
            .host
            .notify_openbot(&openbot.cli, &openbot.agent, &openbot.task)?
        {
            OpenBotNotify::Delivered { delivery_id } => {
                self.host.log(&format!(
                    "openbot: pedido entregue ao {}{}",
                    openbot.agent,
                    delivery_id
                        .map(|id| format!(" (deliveryId {id})"))
                        .unwrap_or_default()
                ));
                Ok(Some(self.host.now()))
            }
            OpenBotNotify::Unreachable => {
                self.host.log(
                    "openbot: não alcançado (OpenBot fechado ou o agente sem \"Local scripts\" ligado)",
                );
                Ok(None)
            }
            OpenBotNotify::Failed { code, detail } => {
                self.host
                    .log(&format!("openbot: falhou (exit {code}): {detail}"));
                Ok(None)
            }
            OpenBotNotify::Timeout => {
                self.host.log(
                    "openbot: sem resposta em 20 s; seguindo (o pedido pode ou não ter chegado)",
                );
                Ok(None)
            }
        }
    }

    fn close_pieces(
        &mut self,
        pieces: &[PieceConfig],
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<Vec<String>> {
        let processes = self.host.snapshot_processes()?;
        let open: Vec<&PieceConfig> = pieces
            .iter()
            .filter(|piece| {
                !piece_pids_excluding_preserved(piece, self.config, &processes, self.self_pid)
                    .is_empty()
            })
            .collect();
        if open.is_empty() {
            self.host.log("apps: nenhum aberto");
            return Ok(Vec::new());
        }

        let preserved = preserved_pids(self.config, &processes);
        let mut child_ids = Vec::new();
        for piece in &open {
            let roots =
                piece_pids_excluding_preserved(piece, self.config, &processes, self.self_pid);
            let preserve_self = self
                .config
                .preserve_children_of
                .iter()
                .any(|id| id == &piece.id);
            for child in descendants(&roots, &processes) {
                if child != self.self_pid && (preserve_self || !preserved.contains(&child)) {
                    child_ids.push(child);
                }
            }
        }
        child_ids.sort_unstable();
        child_ids.dedup();

        outcome.actions.push(format!(
            "fechando: {}",
            open.iter()
                .map(|piece| piece.display_name())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        if dry_run {
            return Ok(open.iter().map(|piece| piece.id.clone()).collect());
        }

        let mut window_pids = Vec::new();
        for piece in &open {
            window_pids.extend(piece_pids_excluding_preserved(
                piece,
                self.config,
                &processes,
                self.self_pid,
            ));
        }
        self.host.close_main_windows(&window_pids)?;
        let deadline = self.host.now() + Duration::from_secs(self.config.close_timeout_secs.max(1));
        while self.host.now() < deadline {
            let mut still_open = false;
            let snapshot = self.host.snapshot_processes()?;
            for piece in &open {
                if !piece_pids_excluding_preserved(piece, self.config, &snapshot, self.self_pid)
                    .is_empty()
                {
                    still_open = true;
                    break;
                }
            }
            if !still_open {
                break;
            }
            self.host.sleep(Duration::from_millis(700));
        }
        for piece in &open {
            let snapshot = self.host.snapshot_processes()?;
            let rest = piece_pids_excluding_preserved(piece, self.config, &snapshot, self.self_pid);
            if !rest.is_empty() {
                self.host.kill_processes(&rest)?;
                self.host.log(&format!(
                    "  {}: encerrado à força (não fechou em {} s)",
                    piece.display_name(),
                    self.config.close_timeout_secs
                ));
            }
        }
        if !child_ids.is_empty() {
            self.host.sleep(Duration::from_secs(2));
            let orphans: Vec<u32> = child_ids
                .into_iter()
                .filter(|pid| self.host.process_alive(*pid))
                .collect();
            if !orphans.is_empty() {
                self.host.kill_processes(&orphans)?;
                self.host.log(&format!(
                    "  processos filhos que sobraram: {} encerrados",
                    orphans.len()
                ));
            }
        }
        Ok(open.iter().map(|piece| piece.id.clone()).collect())
    }

    fn launch_piece(
        &mut self,
        piece: &PieceConfig,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        let processes = self.host.snapshot_processes()?;
        if !piece_pids_excluding_preserved(piece, self.config, &processes, self.self_pid).is_empty()
        {
            self.host
                .log(&format!("  {}: já está aberto", piece.display_name()));
            return Ok(());
        }
        outcome
            .actions
            .push(format!("abrindo {}", piece.display_name()));
        if dry_run {
            return Ok(());
        }
        if piece.aumid.as_deref().unwrap_or("").is_empty()
            && piece.exe.as_deref().unwrap_or("").is_empty()
        {
            self.host.log(&format!(
                "  {}: sem aumid/exe para abrir",
                piece.display_name()
            ));
            return Ok(());
        }
        self.host.launch_piece(piece)
    }

    fn stop_docker(&mut self, dry_run: bool, outcome: &mut ModeOutcome) -> Result<()> {
        if !self.host.docker_cli_available() {
            self.host.log("docker: CLI não encontrada");
        } else if !self.host.docker_running() {
            self.host.log("docker: já parado");
        } else {
            outcome
                .actions
                .push("hindsight: parando o container (docker compose stop)".to_string());
            if !dry_run {
                let _ = self
                    .host
                    .docker_compose_stop(&self.config.hindsight.compose);
            }
            outcome
                .actions
                .push("docker: desligando o Docker Desktop".to_string());
            if !dry_run {
                let _ = self.host.docker_desktop_stop();
            }
        }
        outcome
            .actions
            .push("docker: encerrando à força o que sobrou do Docker Desktop".to_string());
        if !dry_run {
            let ids = self.host.leftover_docker_pids()?;
            if !ids.is_empty() {
                self.host.kill_processes(&ids)?;
            }
        }
        outcome
            .actions
            .push("wsl: desligando a máquina virtual (wsl --shutdown)".to_string());
        if !dry_run {
            let _ = self.host.wsl_shutdown();
            let deadline = self.host.now() + Duration::from_secs(15);
            while self.host.vmmem_running() && self.host.now() < deadline {
                self.host.sleep(Duration::from_secs(1));
            }
        }
        Ok(())
    }

    fn start_docker(&mut self, dry_run: bool, outcome: &mut ModeOutcome) -> Result<()> {
        if !self.host.docker_cli_available() {
            self.host.log("docker: CLI não encontrada");
            return Ok(());
        }
        if !self.host.docker_running() {
            outcome
                .actions
                .push("docker: ligando o Docker Desktop".to_string());
            if !dry_run {
                self.host.docker_desktop_start()?;
                let _ = self.wait_until(240, |host| host.docker_info_ok());
            }
        } else {
            self.host.log("docker: já ligado");
        }
        if self.host.hindsight_healthy(&self.config.hindsight.health) {
            self.host.log("hindsight: já no ar");
            return Ok(());
        }
        outcome
            .actions
            .push("hindsight: subindo o container (docker compose up -d)".to_string());
        if !dry_run {
            self.host
                .docker_compose_up(&self.config.hindsight.compose)?;
            let health = self.config.hindsight.health.clone();
            if self.wait_until(240, |host| host.hindsight_healthy(&health)) {
                self.host.log("hindsight: no ar (healthy)");
            }
        }
        Ok(())
    }

    fn stop_task(
        &mut self,
        piece: &PieceConfig,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        outcome
            .actions
            .push(format!("{}: parando", piece.display_name()));
        if dry_run {
            return Ok(());
        }
        if let Some(task) = piece.task.as_deref() {
            let _ = self.host.stop_scheduled_task(task);
        }
        self.host.sleep(Duration::from_secs(1));
        let processes = self.host.snapshot_processes()?;
        let pids = piece_pids_excluding_preserved(piece, self.config, &processes, self.self_pid);
        if !pids.is_empty() {
            self.host.kill_processes(&pids)?;
        }
        Ok(())
    }

    fn start_task(
        &mut self,
        piece: &PieceConfig,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        let processes = self.host.snapshot_processes()?;
        if !piece_pids_excluding_preserved(piece, self.config, &processes, self.self_pid).is_empty()
        {
            self.host
                .log(&format!("{}: já rodando", piece.display_name()));
            return Ok(());
        }
        outcome
            .actions
            .push(format!("{}: ligando", piece.display_name()));
        if dry_run {
            return Ok(());
        }
        if let Some(task) = piece.task.as_deref() {
            self.host.start_scheduled_task(task)?;
            let piece_clone = piece.clone();
            let config = self.config;
            let self_pid = self.self_pid;
            let _ = self.wait_until(30, |host| {
                host.snapshot_processes()
                    .map(|processes| {
                        !piece_pids_excluding_preserved(&piece_clone, config, &processes, self_pid)
                            .is_empty()
                    })
                    .unwrap_or(false)
            });
        }
        Ok(())
    }

    fn set_schedule(
        &mut self,
        piece: &PieceConfig,
        enabled: bool,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        let Some(task) = piece.task.as_deref() else {
            return Ok(());
        };
        match self.host.scheduled_task_enabled(task)? {
            None => {
                self.host
                    .log(&format!("{}: tarefa não encontrada", piece.display_name()));
            }
            Some(current) if current == enabled => {
                self.host.log(&format!(
                    "{}: já {}",
                    piece.display_name(),
                    if enabled { "ativada" } else { "desativada" }
                ));
            }
            Some(_) => {
                outcome.actions.push(format!(
                    "{}: {}",
                    piece.display_name(),
                    if enabled { "reativando" } else { "desativando" }
                ));
                if !dry_run {
                    self.host.set_scheduled_task_enabled(task, enabled)?;
                }
            }
        }
        Ok(())
    }

    fn set_game_mode(
        &mut self,
        piece: &PieceConfig,
        enabled: bool,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        if self.host.windows_game_mode()? == enabled {
            self.host.log(&format!(
                "{}: já {}",
                piece.display_name(),
                if enabled { "ligado" } else { "desligado" }
            ));
            return Ok(());
        }
        outcome.actions.push(format!(
            "{}: {}",
            piece.display_name(),
            if enabled { "ligando" } else { "desligando" }
        ));
        if !dry_run {
            self.host.set_windows_game_mode(enabled)?;
        }
        Ok(())
    }

    fn resume_orca(
        &mut self,
        state: &mut State,
        dry_run: bool,
        outcome: &mut ModeOutcome,
    ) -> Result<()> {
        if !self.host.orca_available() {
            return Ok(());
        }
        let pending = state.orca_resume.clone();
        let opened = if dry_run {
            self.host.process_orca_running()
        } else {
            self.wait_until(60, |host| host.process_orca_running())
        };
        if !opened {
            self.host.log(&format!(
                "orca: fechado; {} agente(s) ficam para a próxima volta ao modo trabalho",
                pending.len()
            ));
            return Ok(());
        }
        if !dry_run {
            if !self.wait_until(180, |host| host.orca_runtime_reachable()) {
                self.host
                    .log("orca: runtime não respondeu; retomada fica para a próxima volta");
                return Ok(());
            }
            self.host.sleep(Duration::from_secs(20));
        }
        let when = state
            .orca_closed_at
            .as_deref()
            .map(|value| format!(" às {value}"))
            .unwrap_or_default();
        let message = format!(
            "O modo jogo fechou o Orca{when} no meio do seu turno e agora ele voltou. Confira o estado (worktree, Run, workers e notas) e continue de onde parou."
        );
        let mut failed = Vec::new();
        for agent in pending {
            outcome.actions.push(format!(
                "orca: retomando {} em {} ({})",
                agent.agent, agent.workspace, agent.title
            ));
            if dry_run {
                continue;
            }
            match self.host.orca_send(&agent.id, &message) {
                Ok(true) => {}
                _ => {
                    self.host.log("  falhou; fica anotado para a próxima volta");
                    failed.push(agent);
                }
            }
        }
        if !dry_run {
            state.orca_resume = failed;
            state.orca_closed_at = None;
        }
        Ok(())
    }

    fn fabrica_summary(&mut self, dry_run: bool, outcome: &mut ModeOutcome) -> Result<()> {
        if !self.host.orca_available() {
            return Ok(());
        }
        if !dry_run && !self.wait_until(180, |host| host.orca_runtime_reachable()) {
            self.host
                .log("fábrica: Orca não respondeu; sem resumo nesta volta");
            return Ok(());
        }
        outcome
            .actions
            .push("fábrica: pedindo o resumo ao bot".to_string());
        if dry_run {
            return Ok(());
        }
        match self
            .host
            .orca_run_automation(&self.config.fabrica_automation_id)
        {
            Ok(true) => {}
            _ => self.host.log("  o resumo não saiu; peça ao bot no Orca"),
        }
        Ok(())
    }

    fn wait_until<F>(&mut self, seconds: u64, mut ready: F) -> bool
    where
        F: FnMut(&mut H) -> bool,
    {
        let deadline = self.host.now() + Duration::from_secs(seconds);
        while self.host.now() < deadline {
            if ready(self.host) {
                return true;
            }
            self.host.sleep(Duration::from_secs(2));
        }
        false
    }
}

pub fn require_session_worker(connected: bool) -> Result<()> {
    if connected {
        Ok(())
    } else {
        bail!(
            "a bandeja pc-guard-tray precisa estar em execução na sessão do usuário para aplicar trabalho/jogo/parsec"
        )
    }
}
