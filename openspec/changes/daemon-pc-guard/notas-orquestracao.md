# Notas de orquestração: daemon-pc-guard
Sessão 1 | agy (gemini-4-neon, medium) | 2026-12-27 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Resolver portão gate_d86be250b442 (PR #2) e merge do PR #1 na dev; depois Onda 3 (3.1..3.6)

## Decisões (com o porquê)
- Orquestrador=agy, Worker=pi, Revisor=codex; Run run_789306ca77b8 com 9 tarefas (1.1=task_2d21a07aad0f, 2.1=task_69913cb7c41d, 3.1=task_b261158a1519, 3.2=task_1cb7baaf84b4, 3.3=task_66e4d9bb1064, 3.4=task_972483514c3f, 3.5=task_6b6a9f3cad11, 3.6=task_41e9fea981d8, 4.1=task_13b917022901).
- PR #1 (1.1, commit 87d938c, https://github.com/LucasKohler/pc-guard/pull/1): revisão Codex R2 limpa (0 achados, comentário postado). merge_seguro bloqueia apenas por billing do GitHub Actions (CI/dev vermelhos) + caminho protegido.
- PR #2 (2.1, commit 9d13527, https://github.com/LucasKohler/pc-guard/pull/2): cargo test ok (36 testes); Codex R1 (12 achados corrigidos) + R2 (1 alto + 7 médios abertos, comentário postado). Portão gate_d86be250b442 aberto.

## Preferências e correções do Lucas
- Lucas autorizou mergear PR #1 sem CI agora e resolver pagamento do GitHub Actions depois.

## Tentativas rejeitadas (tarefa: motivo)
- 1.1 R1: removida guarda hashFiles Cargo.toml (87d938c); 2.1 R1: 12 achados corrigidos em 9d13527; 2.1 R2: 8 achados abertos no gate_d86be250b442.

## Pendências e dúvidas abertas
- [Lucas] Merge manual do PR #1 na dev (ou regularizar billing do GitHub Actions para CI ficar verde e liberar merge_seguro).
- [Lucas] Resolver portão gate_d86be250b442 sobre os 8 achados da R2 no PR #2 (1 alto em pipe.rs:99 + 7 médios em thermal.rs/client.rs/transport.rs/config.rs).
- Após merge do PR #1 e PR #2 na dev: marcar [x] em 1.1 e 2.1, limpar worktrees daemon-pc-guard-1-1 e daemon-pc-guard-2-1, e lançar Onda 3 em paralelo (3.1..3.6, até 4 workers).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Worktrees abertos aguardando merge/decisão: daemon-pc-guard-1-1 (PR #1) e daemon-pc-guard-2-1 (PR #2).
