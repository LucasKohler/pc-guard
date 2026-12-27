# Design

## Context

Veja `proposal.md` para motivação e escopo. O repositório atualmente contém apenas a estrutura inicial de governança (`.agents/`, `.github/workflows/validar.yml`, `openspec/`, `README.md`), sem código Rust. O ambiente alvo é Windows (KOHLER-PC), com toolchain Rust já instalada (`rustc`/`cargo`). O CI atual em `.github/workflows/validar.yml` roda em `ubuntu-latest` e só aciona `cargo test` para `^(src|tests?)/`, o que exige ajuste em uma fatia dedicada antes dos PRs de código.

## Goals / Non-Goals

**Goals:**
- Separar claramente domínio puro (testável em qualquer máquina sem hardware/privilégios) de adaptadores Windows (Event Log, NVML, LHM, Win32 Display, SCM, Named Pipe, Tray).
- Permitir desenvolvimento paralelo em ondas sem disputa de arquivos entre workers.
- Garantir contratos fechados de configuração TOML, estado persistido e protocolo IPC antes da implementação dos módulos.

**Non-Goals:**
- Não implementar controle de curva PWM de ventoinhas nem over/underclock.
- Não criar banco de dados SQLite/relacional: arquivos JSON atômicos (write-temp + rename) bastam para estado e fila de alertas.
- Não embutir driver de kernel próprio para sensores de CPU: delegar ao LibreHardwareMonitor (conforme decisão do Lucas).

## Decisions

### 1. Workspace Cargo com crates por domínio + adaptadores por traits
- **Decisão**: estruturar um workspace Cargo (`members = ["crates/*"]`) com `pc-guard-core` contendo todos os tipos, regras puras e traits de porta (`PowerEventSource`, `TelemetrySource`, `AlertSink`, `ProfileBackend`), e cada subsistema em seu próprio crate.
- **Motivo**: permite testar 100% das regras (histerese, cooldown, deduplicação, fila offline, rollback de perfis, protocolo IPC) com mocks em `cargo test`, sem depender de GPU NVIDIA, LHM rodando ou privilégios de Administrador no CI.
- **Alternativa descartada**: binário monolítico em `src/` — geraria disputa constante de arquivos entre workers e dificultaria isolar dependências de GUI (`tray-icon`) das do serviço (`windows-service`).

### 2. Leitura do LibreHardwareMonitor via HTTP JSON local (primário) + WMI opcional
- **Decisão**: `pc-guard-telemetry` consulta o servidor web local do LibreHardwareMonitor (`http://127.0.0.1:8085/data.json`, configurável) como fonte primária para CPU/fans e oferece adaptador WMI (`root\LibreHardwareMonitor`) selecionável na configuração. GPU NVIDIA usa `nvml-wrapper` diretamente (fallback para LHM se NVML falhar).
- **Motivo**: o endpoint JSON do LHM é simples, estável, trivial de testar com fixtures JSON reais e não exige COM/WMI dentro de threads assíncronas do serviço; manter o adaptador WMI opcional cobre quem preferir não ligar o servidor HTTP do LHM.
- **Alternativa descartada**: apenas WMI — COM threading em serviços Rust adiciona fragilidade e dificulta testes unitários.

### 3. IPC via Windows Named Pipe (`\\.\pipe\pc-guard`) com JSON-Lines (NDJSON)
- **Decisão**: protocolo request/response sobre Named Pipe Windows usando `tokio::net::windows::named_pipe`, com uma linha JSON por mensagem (`\n`), campo `version: 1` e ACL restrita (SYSTEM + administradores/usuário local via SDDL).
- **Motivo**: atende à escolha do Lucas (Named Pipe), evita abrir porta TCP local, funciona nativamente entre serviço (Session 0) e tray/CLI (sessão do usuário) e permite testes em memória com `tokio::io::duplex`.
- **Alternativa descartada**: HTTP localhost ou gRPC — overhead desnecessário e exposição de porta local.

### 4. Persistência local atômica em `%ProgramData%\pc-guard`
- **Decisão**: configuração em `%ProgramData%\pc-guard\config.toml`, estado persistido (último `EventRecordID` processado, perfil ativo, snapshot anterior de perfil) em `state.json` e fila de alertas offline em `alert-queue.json`, sempre escritos de forma atômica (arquivo temporário + rename). Credenciais do Telegram lidas de variáveis de ambiente (`PC_GUARD_TELEGRAM_TOKEN`, `PC_GUARD_TELEGRAM_CHAT_ID`) ou de um arquivo `secrets.toml` local com permissão restrita (nunca versionado).
- **Motivo**: `%ProgramData%\pc-guard` é acessível pelo Serviço (SYSTEM) e legível pelo usuário; gravação atômica impede corrupção em queda de energia.
- **Alternativa descartada**: registro do Windows ou SQLite — mais complexo para editar manualmente e inspecionar.

### 5. Perfis de setup reversíveis com `dry-run` e snapshot prévio
- **Decisão**: cada perfil no TOML declara opcionalmente `power_plan` (alias como `balanced`/`high_performance`/`power_saver` ou GUID), `displays` (lista de `{ device, width, height, refresh_hz }`), `launch_apps` e `close_apps`. Antes de aplicar, o backend captura `ProfileSnapshot` (GUID do plano ativo + modos atuais dos monitores). Se a troca de monitor falhar, o executor reverte automaticamente ao snapshot.
- **Motivo**: perfis iniciais simples (`trabalho`, `dev-pessoal`, `jogo`, `parsec`) fáceis de ajustar no TOML sem risco de deixar o monitor sem imagem.

## Risks / Trade-offs

- **CI Windows em PRs** → `.github/workflows/validar.yml` precisa rodar em `windows-latest` para compilar crates Windows (`windows`, `windows-service`, `tray-icon`). Mitigação: fatia 1.1 dedicada ao CI (merge pelo Lucas) antes do código Rust.
- **Session 0 Isolation no Windows** → o serviço roda em Session 0 e não pode abrir janelas interativas diretamente na sessão do usuário nem manipular displays de outra sessão em alguns cenários. Mitigação: para ações de sessão de usuário (abrir apps GUI / ajustar display quando o serviço não tiver acesso à estação de trabalho), o serviço coordena ou delega via protocolo IPC/sessão do usuário, mantendo `powercfg` no serviço e `pc-guard-tray`/CLI aptos a executar ações de sessão quando necessário (detalhado no contrato IPC abaixo).
- **LibreHardwareMonitor não iniciado** → leitura de CPU/fans falha. Mitigação: degradação graciosa (NVML continua operando, status indica fonte LHM indisponível e alerta operacional único com cooldown).

## Paralelismo

### 1. Arquivos que cada módulo toca
- **CI (`1.1`)**: `.github/workflows/validar.yml`
- **Base + IPC (`2.1`)**: `Cargo.toml`, `crates/pc-guard-core/**`, `crates/pc-guard-ipc/**`
- **Notificações (`3.1`)**: `crates/pc-guard-notify/**`
- **Energia (`3.2`)**: `crates/pc-guard-power/**`
- **Telemetria (`3.3`)**: `crates/pc-guard-telemetry/**`
- **Perfis (`3.4`)**: `crates/pc-guard-profiles/**`
- **CLI (`3.5`)**: `crates/pc-guard-cli/**`
- **Tray (`3.6`)**: `crates/pc-guard-tray/**`
- **Serviço + Docs (`4.1`)**: `crates/pc-guard-service/**`, `README.md`

### 2. Arquivos potencialmente disputados e solução
- **`Cargo.toml` (workspace raiz)**: resolvido integralmente na base (`2.1`) usando `members = ["crates/*"]` e pré-declarando todas as `[workspace.dependencies]` listadas no `proposal.md`. Assim, nenhum crate da Onda 3 ou 4 precisa tocar no `Cargo.toml` da raiz.
- **Tipos compartilhados e protocolo IPC**: resolvidos integralmente na base (`2.1`) em `crates/pc-guard-core` e `crates/pc-guard-ipc`. As fatias da Onda 3 apenas consomem esses crates via `path = "../pc-guard-core"` e `path = "../pc-guard-ipc"`.
- **`Cargo.lock`**: ignorado ou atualizado apenas na integração final (`4.1`); não entra em `ALVOS` das fatias paralelas da Onda 3.

### 3. Contratos fechados entre as partes (definidos em `2.1`)
- **Configuração (`pc_guard_core::config::AppConfig`)**:
  - `[general]`: `host_name`, `poll_interval_secs`, `pipe_name` (default `\\.\pipe\pc-guard`), `data_dir`.
  - `[telegram]`: `enabled`, `bot_token_env`, `chat_id_env`, `secrets_file`, `max_retries`, `base_backoff_secs`.
  - `[power]`: `enabled`, `event_ids` (default `[41, 6008]`), `lookback_hours` (default `24`).
  - `[thermal]`: `enabled`, `lhm_url` (default `http://127.0.0.1:8085/data.json`), `lhm_mode` (`"http"` | `"wmi"`), `cpu_warn_c`, `cpu_crit_c`, `gpu_warn_c`, `gpu_crit_c`, `hysteresis_c`, `cooldown_secs`, `sustain_secs`, `fan_zero_rpm_guard_temp_c`, `fan_zero_rpm_cycles`, `notify_recovery`.
  - `[profiles.<nome>]`: `description`, `power_plan`, `displays: Vec<DisplayTarget>`, `launch_apps: Vec<AppLaunch>`, `close_apps: Vec<String>`. Inclui função `AppConfig::default_starter()` com os perfis `trabalho`, `dev-pessoal`, `jogo`, `parsec`.
- **Protocolo IPC (`pc_guard_core::ipc`)**:
  - Framing: 1 linha JSON (`\n`) por mensagem.
  - `IpcRequest { version: u8, id: String, command: IpcCommand }` onde `IpcCommand` é enum tagged (`type`):
    - `GetStatus`
    - `ListProfiles`
    - `ApplyProfile { name: String, dry_run: bool }`
    - `RevertProfile`
    - `ReloadConfig`
    - `SendTestAlert { message: Option<String> }`
  - `IpcResponse { version: u8, id: String, ok: bool, payload: Option<IpcPayload>, error: Option<String> }` onde `IpcPayload` inclui `Status(DaemonStatus)`, `Profiles(Vec<ProfileSummary>)`, `ProfileApplied(ProfileApplyReport)`, `Ack { message: String }`.
- **Traits de porta (`pc_guard_core::ports`)**:
  - `PowerEventSource`: `fn poll_events(&self, since_record_id: Option<u64>) -> Result<Vec<PowerEvent>>`
  - `TelemetrySource`: `async fn sample(&self) -> Result<TelemetrySnapshot>`
  - `AlertSink`: `async fn send(&self, alert: &AlertMessage) -> Result<()>`
  - `ProfileBackend`: `fn capture_snapshot(&self) -> Result<ProfileSnapshot>`, `fn apply(&self, profile: &ProfileConfig, dry_run: bool) -> Result<ProfileApplyReport>`, `fn restore(&self, snapshot: &ProfileSnapshot) -> Result<()>`

### 4. O que é sequencial mesmo e por quê
- **Onda 1 (`1.1`, 1 tarefa)**: altera `.github/workflows/validar.yml` (CI) para `windows-latest` e escopo `crates/`. Precisa entrar primeiro (com merge do Lucas) para que todos os PRs Rust sejam validados corretamente no CI desde a Onda 2.
- **Onda 2 (`2.1`, 1 tarefa)**: cria o workspace `Cargo.toml`, `pc-guard-core` e `pc-guard-ipc` com todos os contratos compartilhados. Todas as 6 fatias da Onda 3 dependem diretamente desses tipos e traits.
- **Onda 4 (`4.1`, 1 tarefa)**: `pc-guard-service` compõe e liga os 4 subsistemas (`notify`, `power`, `telemetry`, `profiles`) + `ipc` + `README.md`, exigindo que todas as fatias da Onda 3 já estejam na `dev`.
