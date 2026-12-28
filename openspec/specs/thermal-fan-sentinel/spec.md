# thermal-fan-sentinel Specification

## Purpose

TBD - created by archiving change daemon-pc-guard. Update Purpose after archive.

## Requirements

### Requirement: Coleta de telemetria térmica e de ventoinhas
O sistema MUST coletar periodicamente temperatura da CPU, temperatura da GPU e rotação (RPM) das ventoinhas disponíveis usando NVML para GPU NVIDIA e LibreHardwareMonitor para sensores de CPU e placa-mãe.

#### Scenario: Leitura completa com NVML e LibreHardwareMonitor ativos
- **WHEN** o ciclo de coleta executa com NVML e LibreHardwareMonitor respondendo normalmente
- **THEN** o sistema atualiza o snapshot de telemetria em memória com temperaturas em graus Celsius, RPM das ventoinhas e timestamp da leitura

#### Scenario: Degradação graciosa quando uma fonte de sensores está indisponível
- **WHEN** o LibreHardwareMonitor ou o driver NVML não responde durante um ciclo de coleta
- **THEN** o sistema mantém a coleta das fontes disponíveis, marca a fonte ausente como indisponível no status e registra aviso em log sem interromper o serviço

### Requirement: Avaliação de limiares térmicos com histerese e cooldown
O sistema MUST avaliar as temperaturas coletadas contra limiares configuráveis de aviso e crítico por componente, aplicando histerese na recuperação e janela de cooldown entre alertas para evitar spam.

#### Scenario: Temperatura ultrapassa o limiar configurado
- **WHEN** a temperatura de CPU ou GPU permanece acima do limiar de aviso ou crítico pela duração mínima configurada
- **THEN** o sistema dispara um alerta no Telegram indicando componente, temperatura atual, limiar excedido e severidade

#### Scenario: Oscilação próxima ao limiar respeita histerese e cooldown
- **WHEN** a temperatura oscila logo abaixo do limiar sem cruzar a margem de histerese ou durante o período de cooldown ativo
- **THEN** o sistema não dispara alertas repetidos até que o cooldown expire ou o componente saia e retorne ao estado de alerta

#### Scenario: Recuperação térmica após alerta
- **WHEN** um componente previamente em alerta cai abaixo do limiar menos a margem de histerese
- **THEN** o sistema retorna o componente ao estado normal e opcionalmente envia notificação de normalização quando habilitada na configuração

### Requirement: Detecção de falha de ventoinha
O sistema MUST detectar ventoinhas críticas em 0 RPM quando o componente monitorado estiver acima de uma temperatura mínima configurada (evitando falsos positivos em modo zero-RPM ocioso). Headers de placa-mãe desconectados ou nunca utilizados, que o LibreHardwareMonitor reporta permanentemente como 0 RPM, MUST NOT ser tratados como falha.

#### Scenario: Ventoinha em 0 RPM sob temperatura elevada
- **WHEN** uma ventoinha monitorada que já foi observada girando (RPM > 0) registra 0 RPM enquanto a temperatura associada está acima do limiar de guarda configurado por ciclos consecutivos
- **THEN** o sistema dispara alerta crítico de possível falha de ventoinha no Telegram

#### Scenario: Ventoinha em 0 RPM em repouso térmico
- **WHEN** uma ventoinha registra 0 RPM com temperatura abaixo do limiar de guarda configurado
- **THEN** o sistema não dispara alerta de falha

#### Scenario: Header desconectado permanece em 0 RPM sob temperatura elevada
- **WHEN** um header de ventoinha permanece em 0 RPM sem nunca ter sido observado girando, mesmo com a temperatura acima do limiar de guarda
- **THEN** o sistema não dispara alerta de falha e o status de saúde permanece ok se as demais ventoinhas e temperaturas estiverem normais

#### Scenario: Ventoinha conectada para de girar sob carga
- **WHEN** uma ventoinha previamente observada com RPM maior que zero cai para 0 RPM sob temperatura acima da guarda, enquanto headers ociosos continuam em 0 RPM
- **THEN** o sistema alerta apenas a ventoinha que parou e não trata os headers nunca vistos girando como falha
