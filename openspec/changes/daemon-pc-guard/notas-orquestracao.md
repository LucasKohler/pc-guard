# Notas de orquestração: daemon-pc-guard
Sessão 2 | agy (gemini-4-neon, medium) | 2026-12-27 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Apos merge de PR #1 e PR #2 na dev: marcar [x] em 1.1/2.1, limpar worktrees e lancar Onda 3 (3.1..3.6)

## Decisões (com o porquê)
- Orquestrador=agy, Worker=pi, Revisor=codex; Run run_789306ca77b8 com 9 tarefas (1.1..4.1).
- PR #1 (1.1, commit 87d938c): R2 limpa (0 achados); ainda OPEN aguardando merge manual do Lucas na dev (billing GitHub Actions).
- PR #2 (2.1, commit 2424559d4600588ed3911bcb4b37011447d2ebb1): todos os 8 achados R2 + 2 R3 + 1 R4 corrigidos; 44 testes locais ok (cargo test); revisao final Codex ctx_8debfcbd206d limpa (0 achados) comentada no PR #2.
- merge_seguro recusou PR #2: [Lucas] pc-guard-core nao listado em Dependencias novas + dev/PR CI falhando por billing do GitHub Actions. Portao DECISAO aberto em task_69913cb7c41d.

## Preferências e correções do Lucas
- Lucas autorizou merge manual do PR #1 sem CI agora e mandou corrigir todos os achados do PR #2 antes da Onda 3.

## Tentativas rejeitadas (tarefa: motivo)
- 1.1 R1: 87d938c; 2.1 R1: 12 achados; 2.1 R2: 8 achados (5ee1790, 84b1eaf); 2.1 R3: 2 achados (bca1062); 2.1 R4: 1 achado medio RID 500 (2424559, assumida correcao pequena); R5: 0 achados.

## Pendências e dúvidas abertas
- Portao DECISAO aberto em task_69913cb7c41d aguardando merge de PR #1 e PR #2 na dev (ou regularizacao de billing Actions).
- Assim que PR #1 e PR #2 estiverem MERGED na dev: marcar [x] em 1.1 e 2.1, remover worktrees filhos daemon-pc-guard-1-1 e daemon-pc-guard-2-1, e lancar Onda 3 (3.1..3.6) em paralelo (ate 4 workers por vez).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Worktrees abertos: daemon-pc-guard-1-1 (PR #1 OPEN) e daemon-pc-guard-2-1 (PR #2 OPEN, revisao limpa).
