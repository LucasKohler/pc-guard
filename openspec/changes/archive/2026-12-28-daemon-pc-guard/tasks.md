# Tasks

## Onda 1

- [x] 1.1 [worker] Ajustar workflow de CI para executar `cargo test` em `windows-latest` e cobrir o workspace Rust (`Cargo.toml`, `Cargo.lock`, `crates/`). *(Fatia de CI: o merge na `dev` é do Lucas.)*
  - ALVOS: `.github/workflows/validar.yml`
  - DEPENDE DE: nada
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/proposal.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: validar sintaxe YAML do workflow e confirmar que a regex de `codigo` em `escopo.sh` casa com `Cargo.toml`, `crates/pc-guard-core/src/lib.rs` e `src/main.rs`, mantendo `nada` intacto.

## Onda 2

- [x] 2.1 [worker] Criar workspace Cargo raiz (`members = ["crates/*"]` e todas as `[workspace.dependencies]` do proposal), biblioteca de domínio `pc-guard-core` (config TOML com perfis iniciais `trabalho`/`dev-pessoal`/`jogo`/`parsec`, persistência atômica de estado, motor de alertas térmicos/fans com histerese/cooldown, deduplicação de eventos de energia, protocolo IPC e traits de porta) e crate `pc-guard-ipc` (servidor/cliente Windows Named Pipe `\\.\pipe\pc-guard` com ACL local e transporte em memória para testes).
  - ALVOS: `Cargo.toml`, `crates/pc-guard-core/**`, `crates/pc-guard-ipc/**`
  - DEPENDE DE: 1.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/design.md`, `openspec/changes/daemon-pc-guard/specs/daemon-ipc-service/spec.md`, `openspec/changes/daemon-pc-guard/specs/thermal-fan-sentinel/spec.md`, `openspec/changes/daemon-pc-guard/specs/setup-profiles/spec.md`
  - TESTES: escrever antes testes unitários cobrindo: (a) geração/validação de `AppConfig::default_starter()` e rejeição de perfil com `refresh_hz <= 0` ou TOML inválido; (b) gravação/leitura atômica de `state.json` e deduplicação por `record_id`; (c) avaliação térmica com sustain, histerese, cooldown e recuperação + detecção de fan 0 RPM com guarda de temperatura; (d) round-trip NDJSON e tratamento de comando malformado no servidor/cliente `pc-guard-ipc` sobre transporte em memória e Named Pipe.

## Onda 3

- [x] 3.1 [worker] Implementar crate `pc-guard-notify` para envio de alertas via Telegram Bot API (`reqwest` com `rustls-tls`), resolução segura de token/chat_id (env vars ou `secrets.toml`, nunca logando o token), fila offline persistida em `alert-queue.json` e retry com backoff exponencial.
  - ALVOS: `crates/pc-guard-notify/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/power-outage-alerts/spec.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: escrever antes testes com servidor HTTP local efêmero (`tokio::net::TcpListener`) cobrindo: envio com sucesso, falha de rede/5xx mantendo alerta na fila persistida e drenando quando a API volta, HTTP 401/403 sem vazar o token nos logs e recarregamento da fila a partir do disco após reinício.

- [x] 3.2 [worker] Implementar crate `pc-guard-power` para leitura e filtragem de eventos de queda de energia e reinício inesperado (Event IDs 41 e 6008 no log `System` do Windows via `windows` crate), com parser desacoplado e deduplicação integrada ao último `EventRecordID` persistido.
  - ALVOS: `crates/pc-guard-power/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/power-outage-alerts/spec.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: escrever antes testes com fixtures XML reais do Windows Event Log cobrindo: extração de eventos 41 e 6008, filtragem de eventos irrelevantes, boot normal sem novos eventos e deduplicação por `record_id <= last_processed`.

- [x] 3.3 [worker] Implementar crate `pc-guard-telemetry` para coleta de temperatura de CPU/GPU e RPM das ventoinhas usando `nvml-wrapper` (GPU NVIDIA) e LibreHardwareMonitor (cliente HTTP JSON local primário + adaptador WMI `root\LibreHardwareMonitor` configurável), com degradação graciosa quando uma fonte não responde.
  - ALVOS: `crates/pc-guard-telemetry/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/thermal-fan-sentinel/spec.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: escrever antes testes com fixtures JSON do LibreHardwareMonitor e mock de NVML cobrindo: parsing de temperatura CPU, GPU e RPM de ventoinhas; degradação graciosa quando LHM está offline (mantendo NVML) ou quando NVML falha (mantendo LHM); e reporte de fonte indisponível no `TelemetrySnapshot`.

- [x] 3.4 [worker] Implementar crate `pc-guard-profiles` para aplicação segura e reversível de perfis de setup (plano de energia via `powercfg`, validação/troca de monitores e Hz via Win32 `EnumDisplaySettingsW`/`ChangeDisplaySettingsExW`, iniciar/fechar apps), capturando snapshot prévio, suportando `dry-run` e rollback automático em erro de display.
  - ALVOS: `crates/pc-guard-profiles/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/setup-profiles/spec.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: escrever antes testes com backends mockados de energia/display/processos cobrindo: aplicação completa de perfil salvando snapshot, modo `dry-run` sem efeitos colaterais, rejeição de modo de monitor não suportado e rollback automático restaurando plano de energia e monitores anteriores quando uma etapa crítica falha.

- [x] 3.5 [worker] Implementar binário CLI `pc-guard` (`crates/pc-guard-cli`) com subcomandos `status`, `profile list|apply [--dry-run]|revert`, `config init|validate|reload`, `test-alert` e `service install|uninstall|status`, comunicando-se via `pc-guard-ipc`.
  - ALVOS: `crates/pc-guard-cli/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/daemon-ipc-service/spec.md`, `openspec/changes/daemon-pc-guard/specs/setup-profiles/spec.md`
  - TESTES: escrever antes testes cobrindo parsing de argumentos (`clap`), `config init`/`validate` em diretório temporário, execução de `status` e `profile apply` contra servidor IPC mockado e código de saída != 0 com mensagem clara quando o Named Pipe está indisponível.

- [x] 3.6 [worker] Implementar aplicativo de bandeja no login `pc-guard-tray` (`crates/pc-guard-tray`) com `tray-icon` + loop Win32, polling periódico via `pc-guard-ipc`, tooltip de saúde/temperaturas/perfil ativo, menu de contexto (trocar perfil, reverter, recarregar config, abrir config, sair) e reconexão automática quando o serviço está offline.
  - ALVOS: `crates/pc-guard-tray/**`
  - DEPENDE DE: 2.1
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/user-tray/spec.md`, `openspec/changes/daemon-pc-guard/proposal.md`
  - TESTES: escrever antes testes unitários da máquina de estado/apresentação da tray cobrindo: formatação de tooltip em estado OK/Alerta/Desconectado, construção e atualização da lista de perfis com marcação do ativo, disparo de comandos IPC ao clicar em trocar perfil ou recarregar config, e transição para `Desconectado` com reconexão automática sem erro fatal.

## Onda 4

- [x] 4.1 [worker] Implementar binário do serviço Windows `pc-guard-service` (`crates/pc-guard-service`) usando `windows-service` e flag `--console`, compondo `power`, `telemetry`, `notify`, `profiles` e servidor `ipc` com encerramento limpo e recarga de configuração; atualizar `README.md` com instruções de build, configuração, instalação do serviço e autostart da bandeja.
  - ALVOS: `crates/pc-guard-service/**`, `README.md`
  - DEPENDE DE: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6
  - VALIDADOR: `cargo test`
  - REF: `openspec/changes/daemon-pc-guard/specs/daemon-ipc-service/spec.md`, `openspec/changes/daemon-pc-guard/design.md`
  - TESTES: escrever antes testes de integração do daemon com fontes/sinks mockados verificando: inicialização e shutdown limpo, detecção de evento 41/6008 disparando alerta no `AlertSink`, ciclo térmico disparando alerta com histerese, e atendimento de requisições `GetStatus`/`ApplyProfile`/`RevertProfile`/`ReloadConfig` pelo servidor IPC.

Próximo passo: sessão nova de agy neste worktree, pedindo: aplicar daemon-pc-guard.
