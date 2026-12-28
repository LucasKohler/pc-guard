# power-outage-alerts Specification

## Purpose

TBD - created by archiving change daemon-pc-guard. Update Purpose after archive.

## Requirements

### Requirement: Detecção de queda de energia e reinício inesperado
O sistema MUST inspecionar o registro de eventos do Windows no boot e periodicamente para identificar eventos de desligamento inesperado (Event ID 41 — Kernel-Power e Event ID 6008 — EventLog), extraindo timestamp, identificador do evento e descrição relevante.

#### Scenario: Reinício inesperado detectado após queda de energia
- **WHEN** o serviço inicia e encontra um evento novo com Event ID 41 ou 6008 no log `System`
- **THEN** o sistema registra a ocorrência no estado persistido e enfileira um alerta de queda de energia para envio ao Telegram contendo tipo de evento, horário e nome do host

#### Scenario: Boot normal sem eventos 41 ou 6008
- **WHEN** o serviço inicia e não há novos eventos 41 ou 6008 após o último registro processado
- **THEN** nenhum alerta de queda de energia é enfileirado

### Requirement: Deduplicação persistida de eventos de energia
O sistema MUST persistir o identificador do último registro de evento processado (record ID) em disco para evitar reenvio duplicado de alertas em reinícios subsequentes do serviço.

#### Scenario: Reinício do serviço após alerta já processado
- **WHEN** o serviço é reiniciado manualmente e os mesmos eventos 41 ou 6008 já processados permanecem no log `System`
- **THEN** o sistema ignora registros com record ID menor ou igual ao último persistido e não envia alertas duplicados

### Requirement: Entrega resiliente de alertas no Telegram com fila offline
O sistema MUST enfileirar alertas em armazenamento local persistido e realizar novas tentativas com backoff exponencial caso a rede ou a API do Telegram estejam indisponíveis após uma queda de energia.

#### Scenario: Rede indisponível logo após o boot
- **WHEN** um alerta é gerado enquanto o acesso à API do Telegram falha por erro de rede ou timeout
- **THEN** o alerta permanece na fila persistida em disco e é reenviado automaticamente assim que a conectividade é restabelecida

#### Scenario: Credenciais do Telegram ausentes ou inválidas
- **WHEN** o token do bot ou o chat ID não estão configurados ou a API retorna erro de autenticação (HTTP 401/403)
- **THEN** o sistema registra o erro em log estruturado sem expor o token e mantém o restante do daemon operacional sem encerrar o serviço
