# daemon-ipc-service Specification

## Purpose

TBD - created by archiving change daemon-pc-guard. Update Purpose after archive.

## Requirements

### Requirement: Execução como serviço do Windows com modo console
O sistema MUST operar como serviço nativo do Windows (`pc-guard`) iniciado automaticamente no boot, e MUST oferecer um modo `--console` para execução interativa e diagnóstico local.

#### Scenario: Ciclo de vida do serviço do Windows
- **WHEN** o Windows Service Control Manager envia comandos de início ou parada ao serviço `pc-guard`
- **THEN** o daemon inicializa seus subsistemas de monitoramento e IPC no start e realiza encerramento limpo (salvando estado e fechando o pipe) no stop

#### Scenario: Execução em modo console para diagnóstico
- **WHEN** o operador executa o binário do serviço com a flag `--console`
- **THEN** o daemon inicia os mesmos subsistemas com logs no terminal e encerra de forma limpa ao receber sinal de interrupção (Ctrl+C)

### Requirement: Servidor e protocolo IPC via Windows Named Pipe
O sistema MUST expor um servidor IPC local via Named Pipe (`\\.\pipe\pc-guard`) com mensagens JSON delimitadas por quebra de linha, versionadas e protegidas por ACL local (restrita ao usuário autorizado e SYSTEM).

#### Scenario: Consulta de status via Named Pipe
- **WHEN** um cliente local (CLI ou bandeja) envia a requisição `get_status` pelo Named Pipe
- **THEN** o serviço responde com JSON contendo estado geral, último snapshot térmico/fans, perfil ativo, fila de alertas pendentes e uptime

#### Scenario: Requisição malformada ou desconhecida
- **WHEN** um cliente envia JSON inválido ou comando não suportado pelo protocolo
- **THEN** o serviço retorna resposta de erro estruturada sem encerrar o servidor nem afetar outras conexões

### Requirement: CLI de controle e administração
O sistema MUST fornecer uma CLI (`pc-guard`) para consultar status, listar/aplicar/reverter perfis, validar ou gerar configuração inicial, disparar alerta de teste e instalar/desinstalar o serviço do Windows.

#### Scenario: Controle de perfis e status via CLI
- **WHEN** o usuário executa `pc-guard status` ou `pc-guard profile apply <nome>`
- **THEN** a CLI envia o comando ao serviço via Named Pipe e exibe a resposta formatada com código de saída 0 em sucesso e diferente de 0 em erro

#### Scenario: Serviço indisponível ao executar comando IPC
- **WHEN** o usuário executa um comando que depende do daemon enquanto o serviço não está em execução
- **THEN** a CLI exibe mensagem clara informando que o serviço `pc-guard` não está acessível pelo Named Pipe e encerra com código de saída diferente de 0
