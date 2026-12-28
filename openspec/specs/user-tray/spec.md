# user-tray Specification

## Purpose

TBD - created by archiving change daemon-pc-guard. Update Purpose after archive.

## Requirements

### Requirement: Ícone de bandeja conectado ao serviço via Named Pipe
O sistema MUST fornecer um aplicativo leve de bandeja (`pc-guard-tray`) iniciado no login do usuário que consulta periodicamente o serviço via Named Pipe e atualiza tooltip e menu com o estado atual.

#### Scenario: Exibição de saúde e perfil ativo na bandeja
- **WHEN** o aplicativo de bandeja recebe um snapshot válido do serviço `pc-guard`
- **THEN** o tooltip exibe o estado de saúde, temperaturas de CPU/GPU e o perfil ativo, e o submenu de perfis marca o perfil atualmente selecionado

#### Scenario: Serviço offline ou reiniciando
- **WHEN** a conexão com o Named Pipe falha ou o serviço está parado
- **THEN** o ícone da bandeja permanece em execução, indica estado `Desconectado` no tooltip e tenta reconectar automaticamente nos ciclos seguintes sem travar o menu

### Requirement: Ações interativas do menu da bandeja
O sistema MUST permitir pelo menu de contexto da bandeja trocar o perfil ativo, reverter o perfil anterior, recarregar a configuração do serviço, abrir o arquivo de configuração no editor padrão e encerrar a bandeja.

#### Scenario: Troca de perfil pelo menu da bandeja
- **WHEN** o usuário seleciona um perfil no submenu `Perfis` da bandeja
- **THEN** a bandeja envia a requisição de aplicação de perfil via Named Pipe ao serviço e atualiza a marcação do perfil ativo após a confirmação

#### Scenario: Recarregar configuração pelo menu da bandeja
- **WHEN** o usuário aciona `Recarregar configuração` no menu da bandeja
- **THEN** a bandeja envia o comando `reload_config` ao serviço e atualiza a lista de perfis disponíveis no submenu
