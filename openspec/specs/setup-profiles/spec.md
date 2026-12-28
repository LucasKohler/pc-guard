# setup-profiles Specification

## Purpose

TBD - created by archiving change daemon-pc-guard. Update Purpose after archive.

## Requirements

### Requirement: Definição declarativa e ajustável de perfis de setup
O sistema MUST carregar perfis de setup a partir do arquivo de configuração TOML local, fornecendo um conjunto inicial simples e editável (`trabalho`, `dev-pessoal`, `jogo`, `parsec`) com plano de energia, configuração de monitores/Hz e listas opcionais de aplicativos a iniciar ou encerrar.

#### Scenario: Carregamento de perfis padrão e customizados
- **WHEN** o usuário gera a configuração inicial ou edita um perfil no arquivo TOML e solicita recarga
- **THEN** o sistema valida os perfis, disponibiliza os quatro perfis iniciais (`trabalho`, `dev-pessoal`, `jogo`, `parsec`) e aceita ajustes ou novos perfis sem recompilação

#### Scenario: Configuração de perfil inválida é rejeitada
- **WHEN** um perfil referencia uma taxa de atualização inválida (<= 0 Hz) ou sintaxe TOML malformada
- **THEN** o sistema recusa a recarga, mantém a configuração anterior ativa e retorna erro descritivo

### Requirement: Aplicação segura e reversível de perfis
O sistema MUST aplicar o perfil solicitado ajustando plano de energia, taxa de atualização/monitores suportados e aplicativos configurados, salvando um snapshot do estado anterior para reversão.

#### Scenario: Aplicação bem-sucedida de perfil
- **WHEN** o usuário solicita a aplicação de um perfil existente (ex.: `jogo`)
- **THEN** o sistema captura o snapshot do estado atual, aplica plano de energia, monitores/Hz validados e ações de aplicativos, e atualiza o perfil ativo no status

#### Scenario: Modo dry-run valida sem alterar o sistema
- **WHEN** o usuário solicita a aplicação de um perfil com a opção `dry-run`
- **THEN** o sistema valida monitores, plano de energia e comandos previstos e retorna o plano de ações sem modificar o estado do Windows

#### Scenario: Reversão ao perfil anterior
- **WHEN** o usuário solicita a reversão após aplicar um perfil, ou uma etapa crítica de monitor falha durante a aplicação
- **THEN** o sistema restaura o plano de energia e os parâmetros de monitor salvos no snapshot anterior e informa o resultado
