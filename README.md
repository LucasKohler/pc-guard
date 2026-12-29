# pc-guard

Daemon de controle, saúde e perfis de setup do KOHLER-PC.

- Detecta quedas de energia e reinícios inesperados (Event Log 41/6008) e avisa no Telegram.
- Monitora temperatura de CPU/GPU e RPM das ventoinhas (NVML + LibreHardwareMonitor).
- Aplica os modos `trabalho` e `jogo` do KOHLER-PC, com overlay automático de monitor do Parsec e mudo nativo do Discord (F15).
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
outra configuração, `--pipe <PIPE>` para outro Named Pipe e `--allowed-user-sid <SID>` para
autorizar o usuário da bandeja/CLI a conectar ao pipe. Também respeita as variáveis de
ambiente `PC_GUARD_CONFIG`, `PC_GUARD_PIPE` e `PC_GUARD_ALLOWED_USER_SID` quando definidas.

## Configuração

O caminho padrão é `%PROGRAMDATA%\pc-guard\config.toml`. Para criar a configuração inicial
com os modos `trabalho` e `jogo`:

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
  só são registrados no log local. Se `enabled = true` e as credenciais estiverem ausentes ou
  inválidas (por exemplo, no ambiente do LocalSystem), o daemon não aborta: registra um
  warning sem expor segredos, inicia com o Telegram degradado e mantém monitoramento e IPC
  ativos, registrando os alertas apenas no log local.
- `[power]`: `enabled`, `poll_interval_secs` e `event_ids` (padrão `[41, 6008]`). Cada evento
  novo gera um alerta e o último `EventRecordID` processado é persistido em `state.json` para
  não repetir avisos após reinício do serviço.
- `[thermal]`: `refresh_hz`, limites `cpu_warn_c`/`cpu_crit_c` e `gpu_warn_c`/`gpu_crit_c`,
  `hysteresis_c`, `sustain_secs`, `cooldown_secs`, guarda de ventoinha (`fan_zero_rpm_guard_temp_c`,
  `fan_zero_rpm_cycles`) e `notify_recovery`.
- `[profiles.<nome>]`: `description`, `power_plan`, `displays` (device, largura, altura, Hz),
  `launch_apps` e `close_apps`. Os modos `trabalho` e `jogo` não forçam energia nem monitor.
  `[profiles.parsec]` em configs antigas é ignorado: Parsec não é perfil.
- `[modes]`: orquestração do setup (`login_mode`, peças, Hindsight, OpenBot, preservação de filhos).
- `[parsec]`: overlay automático de monitor (não é perfil): 1920x1080@60 com correção 59 Hz,
  fallback 2560x1440@165, intervalo de 3 s e graça de 15 s. Lê `%APPDATA%\Parsec\log.txt` e `log.txt.1`.
- `[discord_mute]`: tecla F15, intervalo de 250 ms e regex das IAs no Consent Store do microfone.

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

### Named Pipe, SID do usuário da bandeja e LocalSystem

Sem `--allowed-user-sid`, o Named Pipe autoriza o usuário atual do processo do daemon. Como
serviço rodando como LocalSystem, esse usuário é o SYSTEM, então a bandeja e o CLI na sessão
do usuário recebem acesso negado. Informe o SID de uma conta de usuário individual válido
(ex.: `S-1-5-21-...-1001`) de uma destas formas:

- `--allowed-user-sid <SID>` na linha de comando do daemon/serviço;
- variável de ambiente de máquina `PC_GUARD_ALLOWED_USER_SID`;
- do mesmo modo, `PC_GUARD_CONFIG` e `PC_GUARD_PIPE` podem definir configuração e pipe.

Descubra o SID do usuário na sessão dele:

```powershell
[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
# ou: whoami /user
```

O CLI de instalação não repassa flags extras ao daemon; para gravar a flag na linha de
comando do serviço, use `sc.exe config` em um prompt elevado:

```powershell
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$binPath = '"C:\Program Files\pc-guard\pc-guard-daemon.exe" --allowed-user-sid ' + $sid
sc.exe config pc-guard binPath= $binPath
Restart-Service -Name pc-guard
```

Ou use a variável de máquina (o SCM herda o ambiente no boot; se o serviço não enxergar a
variável recém-criada, reinicie o Windows):

```powershell
[Environment]::SetEnvironmentVariable('PC_GUARD_ALLOWED_USER_SID', $sid, 'Machine')
Restart-Service -Name pc-guard
```

As opções `--config`, `--pipe` e `--allowed-user-sid` da linha de comando do processo são
preservadas na inicialização do serviço; overrides explícitos vindos nos argumentos do SCM
(por exemplo, `Start-Service`) têm precedência, com fallback para as variáveis de ambiente e
os padrões. Um SID inválido ou inexistente faz a criação do pipe falhar na inicialização.

### Sessão 0 e Sessão 1

O serviço `pc-guard` continua em LocalSystem (Sessão 0) para energia, temperatura, IPC e CLI.
A bandeja `pc-guard-tray` é o worker da Sessão 1: troca de monitor (`ChangeDisplaySettingsEx`
com flags 0), abertura/fechamento de apps e AUMIDs, HKCU (Game Bar e microfone), leitura de
`%APPDATA%\Parsec\log.txt`, `SendInput` F15 e o prompt de confirmação do modo jogo.
`pc-guard profile apply trabalho|jogo` (e o overlay `parsec`, se ainda for disparado pelo CLI)
só conclui se a bandeja estiver em execução na sessão do usuário. O perfil ativo continua
`trabalho` ou `jogo` enquanto o Parsec só ajusta o monitor.

### Atualizar `C:\ProgramData\pc-guard\config.toml` no KOHLER-PC

Depois de instalar os binários novos:

```powershell
# Gere um arquivo de referência e compare com o config atual
& 'C:\Program Files\pc-guard\pc-guard.exe' --config C:\ProgramData\pc-guard\config.toml.new config init
```

No `config.toml` em uso:

1. Remova o perfil `dev-pessoal` e os exemplos Outlook/Teams/Steam.
2. Deixe `trabalho` e `jogo` sem `power_plan`/`displays`, salvo se quiser forçar algum valor.
3. Acrescente as seções `[modes]`, `[parsec]` e `[discord_mute]` (o `config init` novo já as traz).
4. Ajuste caminhos de Hindsight, OpenBot, AUMIDs e executáveis se o perfil do usuário não for `C:\Users\lucas`.
5. Rode `pc-guard.exe config validate` e `pc-guard.exe config reload`.
6. Mantenha `pc-guard-tray.exe` no Startup; sem a bandeja os modos e o Parsec automático não executam na sessão do usuário.
7. Pode desativar os atalhos antigos de `modo-jogo`, `modo-parsec` e `Mudo no Discord`.

## Bandeja e autostart no logon

A bandeja (`pc-guard-tray.exe`) roda na sessão do usuário, não como serviço. Ela consulta o
daemon pelo Named Pipe `\\.\pipe\pc-guard` (ou `PC_GUARD_PIPE`) e precisa do SID do usuário
configurado no serviço LocalSystem conforme acima; alterna perfis, reverte o último perfil e
recarrega a configuração. Para iniciar automaticamente no logon, crie um atalho na pasta
Startup do usuário apontando para o executável:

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
