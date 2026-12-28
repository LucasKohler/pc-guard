# Notas de orquestração: daemon-pc-guard
Sessão 4 | agy (gemini-4-neon, medium) | 2026-12-28 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Lancar 4.1 (task_13b917022901, pc-guard-service + README.md) a partir de origin/dev (8b2176da)

## Decisões (com o porquê)
- Lote 4 (Sessao 4) concluiu toda a Onda 3 na dev: 3.5 (PR #7, merge aacc0552, CI dev verde) e 3.6 (PR #8, merge 8b2176da, CI dev verde, R1 8 achados corrigidos em 2 lotes + R2 5 achados de borda justificados).
- Lucas resolveu gate_52ade4129733 autorizando os crates internos do workspace (pc-guard-ipc, pc-guard-notify, pc-guard-power, pc-guard-telemetry, pc-guard-profiles) em Dependencias novas do proposal.md (commit a5f32fc).
- Todos os worktrees da Onda 3 (3.1..3.6) removidos; dev verde em 8b2176da com todas as dependencias da Onda 4 prontas.

## Preferências e correções do Lucas
- Lucas autorizou repo publico, liberou os crates internos do workspace em Dependencias novas e quer todos os merges na dev via merge_seguro.

## Tentativas rejeitadas (tarefa: motivo)
- 3.6 R1 (Codex ctx_61abc0f3601f): 8 achados corrigidos em 2 lotes no mesmo worker Pi (ctx_5a25e698aa76 + ctx_ef14d889ae89); R2 (Codex ctx_e4f18fc701d6): 5 achados de borda justificados.

## Pendências e dúvidas abertas
- Lancar Onda 4: tarefa 4.1 (task_13b917022901, pc-guard-service + README.md) a partir de origin/dev (8b2176da), passar por gate 3, PR, CI, revisao Codex e merge_seguro.
- Apos 4.1 na dev com conferir_dev ok: arquivar daemon-pc-guard, abrir PR final de estado, fazer 1 retain no Hindsight e avisar a fabrica (terminou).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Worktrees 3.5 e 3.6 removidos apos merge_seguro na dev.
