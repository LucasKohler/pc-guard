# setup-profiles Specification

## Purpose

Perfis e modos reais do KOHLER-PC: `trabalho`, `jogo` e `parsec`, com orquestração nativa do setup de IA e troca de monitor do Parsec.

## Requirements

### Requirement: Definição declarativa e ajustável de perfis de setup
O sistema MUST carregar perfis de setup a partir do arquivo de configuração TOML local, fornecendo os modos `trabalho`, `jogo` e `parsec`. Os modos `trabalho` e `jogo` MUST NOT forçar plano de energia nem troca de monitor, salvo se o perfil declarar esses campos. A configuração MUST incluir as seções `[modes]`, `[parsec]` e `[discord_mute]` com padrões equivalentes aos utilitários anteriores.

#### Scenario: Carregamento de perfis padrão e customizados
- **WHEN** o usuário gera a configuração inicial ou edita um perfil no arquivo TOML e solicita recarga
- **THEN** o sistema valida os perfis, disponibiliza `trabalho`, `jogo` e `parsec` e aceita ajustes ou novos perfis sem recompilação

#### Scenario: Configuração de perfil inválida é rejeitada
- **WHEN** um perfil referencia uma taxa de atualização inválida (<= 0 Hz) ou sintaxe TOML malformada
- **THEN** o sistema recusa a recarga, mantém a configuração anterior ativa e retorna erro descritivo

### Requirement: Aplicação segura e reversível de perfis
O sistema MUST aplicar o perfil solicitado. Para `trabalho` e `jogo`, MUST executar a orquestração do setup (Orca, OpenBot, fechamento educado/forçado com preservação de filhos, Docker/Hindsight/WSL, tarefas agendadas e Modo de Jogo do Windows) na sessão interativa do usuário. Para `parsec`, MUST trocar o monitor para 1920x1080 reconhecendo 59/60 Hz, sem gravar o modo no registro.

#### Scenario: Aplicação bem-sucedida de perfil
- **WHEN** o usuário solicita a aplicação de um perfil existente (ex.: `jogo`)
- **THEN** o sistema aplica as ações do modo e atualiza o perfil ativo no status

#### Scenario: Modo dry-run valida sem alterar o sistema
- **WHEN** o usuário solicita a aplicação de um perfil com a opção `dry-run`
- **THEN** o sistema retorna o plano de ações sem modificar o estado do Windows

#### Scenario: Reversão ao perfil anterior
- **WHEN** o usuário solicita a reversão após aplicar um perfil genérico, ou uma etapa crítica de monitor falha durante a aplicação
- **THEN** o sistema restaura o plano de energia e os parâmetros de monitor salvos no snapshot anterior e informa o resultado
