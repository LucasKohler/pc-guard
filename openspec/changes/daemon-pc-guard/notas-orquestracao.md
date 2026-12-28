# Notas de orquestração: daemon-pc-guard
Sessão 3 | agy (gemini-4-neon, medium) | 2026-12-27 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Lancar 3.6 (task_41e9fea981d8, pc-guard-tray) a partir de origin/dev e checar resolucao do portao de 3.5 (PR #7)

## Decisões (com o porquê)
- Lote 3 (Sessao 3) concluiu 3.1 (PR #5, merge 42c9b086), 3.2 (PR #4, merge a23b53a2), 3.3 (PR #3, merge 406b2044) e 3.4 (PR #6, merge 01d67b9a) na dev com CI verde, R1+R2 Codex e worktrees removidos.
- Modo autonomo ativo ate 28/12 08:17: achados de borda/contrato remanescentes da R2 nos PRs #3..#7 foram justificados e registrados via fila(acao='decidir') respeitando o teto de 2 rodadas do REVIEW.md.
- PR #7 (3.5 pc-guard-cli, commit 53d60af, CI verde, R2 concluida) recusado pelo merge_seguro por motivo [Lucas]: dependencia interna pc-guard-ipc nao declarada em Dependencias novas do proposal.md. Portao DECISAO aberto; 3.6 nao depende de 3.5 e pode ser adiantada na Sessao 4.

## Preferências e correções do Lucas
- Lucas autorizou repo publico, liberou pc-guard-core e quer merges via merge_seguro. Modo autonomo ativo ate 28/12 08:17 (exceto motivos [Lucas]).

## Tentativas rejeitadas (tarefa: motivo)
- R1->R2 corrigidas em 1 rodada para 3.1..3.5 (todos os testes verdes e CI verde).

## Pendências e dúvidas abertas
- Aguardando [Lucas] no portao de 3.5 (PR #7, worktree daemon-pc-guard-3-5 mantido) para liberar pc-guard-ipc (e crates internos para 3.6/4.1) e rodar merge_seguro no PR #7.
- Adiantar 3.6 (task_41e9fea981d8, pc-guard-tray) a partir de origin/dev (01d67b9a) na Sessao 4.
- Apos Onda 3 toda na dev: lancar Onda 4 (4.1 task_13b917022901, pc-guard-service + README.md).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Worktree daemon-pc-guard-3-5 mantido aguardando merge_seguro do PR #7 apos decisao [Lucas].
