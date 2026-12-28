# pc-guard

Daemon de controle, saúde e perfis de setup do KOHLER-PC.

- Detecta quedas de energia e reinícios inesperados (Event Log 41/6008) e avisa no Telegram.
- Monitora temperatura de CPU/GPU e RPM das ventoinhas (NVML + LibreHardwareMonitor).
- Aplica perfis de setup (trabalho, dev-pessoal, jogo, parsec): monitores/Hz, energia e apps.
- Expõe o estado e os perfis por Named Pipe (`\\.\pipe\pc-guard`) para o CLI e a bandeja.

Escrito em Rust, local e reversível.

## Estrutura do workspace

| Crate | Binário | Função |
| --- | --- | --- |
| `pc-guard-service` | `pc-guard-daemon.exe` (e alias `pc-guard-service.exe`) | Serviço Windows/daemon: energia, telemetria, perfis, alertas e servidor IPC |
| `pc-guard-cli` | `pc-guard.exe` | CLI de status, perfis, configuração e instalação do serviço |
| `pc-guard-tray` | `pc-guard-tray.exe` | Bandeja do usuário (status, perfis, revert, recarregar config) |
| `pc-guard-core`, `pc-guard-power`, `pc-guard-telemetry`, `pc-guard-notify`, `pc-guard-profiles`, `pc-guard-ipc` | — | Bibliotecas de domínio e integrações |

## Requisitos e build

- Windows 10/11 x64.
- Rust estável (toolchain MSVC) e Visual Studio Build Tools.
- Para o serviço: PowerShell/cmd como Administrador na instalação.

Na raiz do repositório:

```powershell
cargo build --release
cargo test
```

Os binários ficam em `target\release\`:

- `pc-guard-daemon.exe` — executável do serviço (ou `pc-guard-service.exe`, mesmo entrypoint).
- `pc-guard.exe` — CLI.
- `pc-guard-tray.exe` — bandeja.

O daemon aceita `--console` para rodar em primeiro plano, `--config <PATH>` para apontar
outra configuração e `--pipe <PIPE>` para outro Named Pipe (também respeita `PC_GUARD_CONFIG`
e `PC_GUARD_PIPE` quando definidos).

## Configuração

O caminho padrão é `%PROGRAMDATA%\pc-guard\config.toml`. Para criar a configuração inicial
com os quatro perfis de exemplo (`trabalho`, `dev-pessoal`, `jogo`, `parsec`):

```powershell
.\target\release\pc-guard.exe config init
.\target\release\pc-guard.exe config validate
```

Para usar outro caminho, passe `--config <PATH>` ao CLI (em `config init`/`validate`) e ao
daemon (`--console --config <PATH>`). O `state.json` e a fila offline `alert-queue.json` ficam
no mesmo diretório do `config.toml`.

Seções principais do `config.toml`:

- `[general]`: `log_level` (`trace`, `debug`, `info`, `warn`, `error`) e `start_minimized`.
- `[telegram]`: `enabled`, `bot_token_env` (padrão `PC_GUARD_TELEGRAM_TOKEN`), `chat_id_env`
  (padrão `PC_GUARD_TELEGRAM_CHAT_ID`), `secrets_file`, `max_retries` e `base_backoff_secs`.
  As credenciais podem vir de variáveis de ambiente ou de um arquivo TOML com `bot_token` e
  `chat_id` (use caminho absoluto para `secrets_file`, pois o serviço roda fora do seu perfil
  de usuário; ex.: `C:\ProgramData\pc-guard\secrets.toml`). Com `enabled = false` os alertas
  só são registrados no log local.
- `[power]`: `enabled`, `poll_interval_secs` e `event_ids` (padrão `[41, 6008]`). Cada evento
  novo gera um alerta e o último `EventRecordID` processado é persistido em `state.json` para
  não repetir avisos após reinício do serviço.
- `[thermal]`: `refresh_hz`, limites `cpu_warn_c`/`cpu_crit_c` e `gpu_warn_c`/`gpu_crit_c`,
  `hysteresis_c`, `sustain_secs`, `cooldown_secs`, guarda de ventoinha (`fan_zero_rpm_guard_temp_c`,
  `fan_zero_rpm_cycles`) e `notify_recovery`.
- `[profiles.<nome>]`: `description`, `power_plan`, `displays` (device, largura, altura, Hz),
  `launch_apps` e `close_apps`.

Recarregar a configuração sem reiniciar o serviço (perfis, limites térmicos, intervalo de
energia e destino dos alertas; configuração inválida é rejeitada e a anterior continua ativa):

```powershell
.\target\release\pc-guard.exe config reload
```

## Execução em primeiro plano (console)

Útil para diagnosticar ou rodar sem instalar o serviço:

```powershell
.\target\release\pc-guard-daemon.exe --console
# ou com outra configuração/pipe:
.\target\release\pc-guard-daemon.exe --console --config C:\caminho\config.toml --pipe \\.\pipe\pc-guard-dev
```

`Ctrl+C` solicita encerramento limpo: as tarefas de energia/telemetria param, o servidor IPC
fecha o Named Pipe e o processo termina com código 0. Em outro terminal, `pc-guard.exe status`
(com o mesmo `--pipe`, se alterado) consulta o daemon.

## Instalação do serviço Windows

Execute em um PowerShell **como Administrador**, a partir da pasta onde estão os binários
(por exemplo, copie `pc-guard.exe`, `pc-guard-daemon.exe` e `pc-guard-tray.exe` para
`C:\Program Files\pc-guard\`):

```powershell
# 1. Configuração inicial (padrão em C:\ProgramData\pc-guard\config.toml)
& 'C:\Program Files\pc-guard\pc-guard.exe' config init
& 'C:\Program Files\pc-guard\pc-guard.exe' config validate

# 2. Instalar o serviço 'pc-guard' (start automático)
& 'C:\Program Files\pc-guard\pc-guard.exe' service install

# O CLI procura pc-guard-daemon.exe ao lado dele; se necessário, informe o caminho:
# & 'C:\Program Files\pc-guard\pc-guard.exe' service install --binary 'C:\Program Files\pc-guard\pc-guard-daemon.exe'

# 3. Iniciar e conferir
Start-Service -Name pc-guard
& 'C:\Program Files\pc-guard\pc-guard.exe' service status
& 'C:\Program Files\pc-guard\pc-guard.exe' status

# 4. Remover (para o serviço, exclui e limpa atalhos de autostart da bandeja)
& 'C:\Program Files\pc-guard\pc-guard.exe' service uninstall
```

O serviço é registrado com o nome `pc-guard`, tipo `OWN_PROCESS`, início automático
(`AutoStart`) e aceita `Stop`/`Shutdown` do Gerenciador de Serviços para encerramento limpo.
Se quiser diagnosticar a inicialização do serviço, rode o mesmo binário com `--console`.

## Bandeja e autostart no logon

A bandeja (`pc-guard-tray.exe`) roda na sessão do usuário, não como serviço. Ela consulta o
daemon pelo Named Pipe `\\.\pipe\pc-guard` (ou `PC_GUARD_PIPE`), alterna perfis, reverte o
último perfil e recarrega a configuração. Para iniciar automaticamente no logon, crie um
atalho na pasta Startup do usuário apontando para o executável:

```powershell
$startup = [Environment]::GetFolderPath('Startup')
$atalho = Join-Path $startup 'pc-guard-tray.lnk'
$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($atalho)
$lnk.TargetPath = 'C:\Program Files\pc-guard\pc-guard-tray.exe'
$lnk.WorkingDirectory = 'C:\Program Files\pc-guard'
$lnk.Description = 'Bandeja do pc-guard'
$lnk.Save()
```

O nome `pc-guard-tray.lnk` é o mesmo removido por `pc-guard.exe service uninstall`. Para
remover o autostart manualmente, basta apagar o atalho em
`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\pc-guard-tray.lnk`. Se o serviço
estiver parado, a bandeja mostra `Desconectado` e reconecta sozinha quando o daemon voltar.
