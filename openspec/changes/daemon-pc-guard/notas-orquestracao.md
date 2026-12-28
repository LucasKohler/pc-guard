# Notas de orquestração: daemon-pc-guard
Sessão 2 | agy (gemini-4-neon, medium) | 2026-12-27 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Lancar 4 primeiros workers da Onda 3 em paralelo (3.1, 3.2, 3.3, 3.4) a partir de origin/dev

## Decisões (com o porquê)
- Orquestrador=agy, Worker=pi, Revisor=codex; Run run_789306ca77b8 com 9 tarefas (1.1..4.1).
- Repo publico, GitHub Actions ativo. 1.1 (PR #1, f61e276, merge 3550fe78) e 2.1 (PR #2, 7f49eed, merge_seguro 89c99e32) concluidas na dev com CI verde, revisoes Codex limpas (0 achados) e worktrees filhos removidos.
- pc-guard-core declarado em Dependencias novas do proposal.md (liberado pelo Lucas). Na Onda 3, se algum crate declarar dependencia interna em pc-guard-ipc, observar que o merge_seguro pode cobrar na linha Dependencias novas (declarar se necessario ou conferir no proposal).
- Lote 2 fechado (7 resultados de worker tratados); passando plantao para Sessao 3 lancar Onda 3 (3.1..3.6) em paralelo (ate 4 workers por vez a partir de origin/dev).

## Preferências e correções do Lucas
- Lucas autorizou repo publico, liberou pc-guard-core e quer merges via merge_seguro seguindo ate a Onda 3/4. Modo autonomo ativo ate 28/12 08:17.

## Tentativas rejeitadas (tarefa: motivo)
- 1.1: R1 (87d938c), CI guard (f61e276, R3 limpa); 2.1: R1..R5 (2424559, R5 limpa, 44 testes ok).

## Pendências e dúvidas abertas
- Lancar Onda 3 em paralelo a partir de origin/dev (ate 4 workers por vez): 3.1 (task_b261158a1519, pc-guard-notify), 3.2 (task_1cb7baaf84b4, pc-guard-power), 3.3 (task_66e4d9bb1064, pc-guard-telemetry), 3.4 (task_972483514c3f, pc-guard-profiles), 3.5 (task_6b6a9f3cad11, pc-guard-cli), 3.6 (task_41e9fea981d8, pc-guard-tray).
- Apos Onda 3 toda na dev: lancar Onda 4 (4.1 task_13b917022901, pc-guard-service + README.md).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Todos os worktrees filhos das Ondas 1 e 2 foram removidos.
