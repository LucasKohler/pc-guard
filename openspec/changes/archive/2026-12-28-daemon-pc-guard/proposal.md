Orquestrador: agy · Revisor: Codex
Trilha: Completa
Dependências novas: pc-guard-core, pc-guard-ipc, pc-guard-notify, pc-guard-power, pc-guard-telemetry, pc-guard-profiles, tokio, serde, serde_json, toml, thiserror, anyhow, tracing, tracing-subscriber, chrono, clap, reqwest, nvml-wrapper, windows, windows-service, tray-icon, directories, tempfile
Migração: nenhuma

# Proposal

## Why

O KOHLER-PC precisa de monitoramento contínuo e local para detectar quedas de energia e reinícios inesperados, vigiar temperatura de CPU/GPU e saúde das ventoinhas, e alternar rapidamente entre perfis de setup (trabalho, dev pessoal, jogo e Parsec) sem depender de ferramentas pesadas, telemetria em nuvem ou intervenções manuais repetitivas. Construir o `pc-guard` em Rust como serviço do Windows + ícone de bandeja no login oferece baixo consumo de recursos, operação desde o boot antes do login do usuário e controle reversível via configuração local.

## What Changes

- Criar workspace Rust (`pc-guard`) composto por serviço do Windows (`pc-guard-service`), bandeja no login (`pc-guard-tray`), CLI (`pc-guard`) e crates de domínio/adaptadores (`core`, `ipc`, `notify`, `power`, `telemetry`, `profiles`).
- Implementar detecção de quedas de energia e reinícios inesperados via Windows Event Log (Event IDs 41 e 6008) com deduplicação persistida e envio resiliente de alertas ao Telegram (com fila offline e retry até a rede voltar).
- Implementar sentinela térmica e de ventoinhas lendo GPU via NVML e CPU/fans via LibreHardwareMonitor (HTTP JSON local e WMI), com histerese, cooldown anti-spam e detecção de ventoinha parada (0 RPM sob temperatura elevada).
- Implementar perfis de setup iniciais simples e ajustáveis em TOML (`trabalho`, `dev-pessoal`, `jogo`, `parsec`) controlando plano de energia, monitores/taxa de atualização (Hz) e aplicativos, com modo `dry-run` e reversão ao estado anterior.
- Implementar comunicação IPC local via Windows Named Pipe (`\\.\pipe\pc-guard`) com protocolo JSON versionado conectando serviço, CLI e bandeja.
- Ajustar o CI (`.github/workflows/validar.yml`) para executar `cargo test` em `windows-latest` cobrindo o workspace Rust (`Cargo.toml`, `crates/`). **Fatia própria de CI: o merge dela é do Lucas.**

### Interface visual (sem protótipo)

A única interface gráfica é o ícone nativo na bandeja do sistema (`pc-guard-tray`, sem janelas customizadas):
- **Tooltip do ícone**: exibe estado do serviço (`OK`, `Alerta`, `Desconectado`), temperaturas atuais de CPU/GPU e perfil ativo.
- **Menu de contexto**: cabeçalho informativo (status + temperaturas), submenu `Perfis` listando os perfis configurados (com marcação no ativo) + ação `Reverter perfil anterior`, ação `Recarregar configuração`, ação `Abrir arquivo de configuração` e ação `Sair da bandeja`.

### Fora de escopo

- Controle ativo de curvas de ventoinha (PWM) ou overclock/undervolt de CPU/GPU.
- Dashboard web, banco de dados relacional ou envio de métricas para serviços em nuvem (além das mensagens de alerta no Telegram Bot API).
- Suporte a Linux ou macOS (alvo exclusivo: Windows no KOHLER-PC).
- Instalador MSI/Inno Setup ou assinatura de código (instalação inicial via subcomando `pc-guard service install`).
- Desligamento automático de emergência do PC (apenas alertas na v1; ações destrutivas ficam fora).

### Risco e como desfazer

- **Riscos**: alteração de taxa de atualização/monitores incorreta ao aplicar perfil (mitigada por validação prévia via `EnumDisplaySettingsW`, modo `dry-run` e rollback automático/manual); falha de acesso ao LibreHardwareMonitor ou NVML (mitigada por degradação graciosa sem derrubar o serviço); registro de serviço do Windows com permissões elevadas (mitigado por instalação explícita via CLI e Named Pipe com ACL restrita).
- **Como desfazer**: `pc-guard service uninstall` remove o serviço e o atalho de login da bandeja; `git revert` dos PRs desfaz integralmente o código no repositório sem deixar migração de banco.

### Fatias

1. **Onda 1 — CI Windows**: ajustar `.github/workflows/validar.yml` para `windows-latest` e escopo do workspace Rust *(merge pelo Lucas)*.
2. **Onda 2 — Base e IPC**: workspace `Cargo.toml`, `pc-guard-core` (config TOML, estado, regras de alerta, tipos de perfil) e `pc-guard-ipc` (Named Pipe + protocolo JSON).
3. **Onda 3 — Módulos e interfaces (paralelo)**: `pc-guard-notify` (Telegram + fila offline), `pc-guard-power` (Event Log 41/6008), `pc-guard-telemetry` (NVML + LibreHardwareMonitor), `pc-guard-profiles` (energia, monitores/Hz, apps, rollback), `pc-guard-cli` (CLI `pc-guard`) e `pc-guard-tray` (bandeja no login).
4. **Onda 4 — Serviço e integração**: `pc-guard-service` (Windows Service + modo `--console` integrando todos os módulos) e documentação de uso no `README.md`.

## Capabilities

### New Capabilities
- `power-outage-alerts`: detecção de quedas de energia e reinícios inesperados (Windows Event Log 41/6008), deduplicação persistida e entrega resiliente de alertas no Telegram com fila offline.
- `thermal-fan-sentinel`: leitura de temperatura de CPU/GPU e RPM das ventoinhas (NVML + LibreHardwareMonitor), avaliação de limiares com histerese/cooldown e alertas de superaquecimento ou falha de ventoinha.
- `setup-profiles`: definição declarativa em TOML e aplicação reversível de perfis de setup (`trabalho`, `dev-pessoal`, `jogo`, `parsec`) abrangendo plano de energia, monitores/Hz e aplicativos.
- `daemon-ipc-service`: execução como serviço do Windows, comunicação IPC via Named Pipe (`\\.\pipe\pc-guard`), configuração compartilhada e CLI de controle (`pc-guard`).
- `user-tray`: ícone nativo na bandeja do Windows iniciado no login do usuário para visualizar saúde/perfil ativo e acionar perfis e recarga via Named Pipe.

### Modified Capabilities
<!-- Nenhuma capacidade existente modificada; projeto novo. -->

## Impact

- Novo workspace Cargo em `Cargo.toml` e `crates/*` (9 crates: 6 bibliotecas + 3 binários).
- Ajuste de CI em `.github/workflows/validar.yml` (execução em `windows-latest` e detecção de `crates/` e `Cargo.toml`).
- Sem alteração em bancos de dados externos; estado local persistido em arquivos JSON/TOML em `%ProgramData%\pc-guard`.
- Requer token/chat_id do bot do Telegram via variável de ambiente ou arquivo local ignorado pelo Git (nunca versionado).
