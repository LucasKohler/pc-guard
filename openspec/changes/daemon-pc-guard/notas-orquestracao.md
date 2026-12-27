# Notas de orquestração: daemon-pc-guard
Sessão 1 | agy (gemini-4-neon, medium) | 2026-12-27 | ADE: Orca (run_789306ca77b8) | branch: LucasKohler/daemon-pc-guard
Próxima tarefa: Corrigir os 8 achados da R2 no PR #2 (daemon-pc-guard-2-1) via worker pi e revalidar com Codex

## Decisões (com o porquê)
- Orquestrador=agy, Worker=pi, Revisor=codex; Run run_789306ca77b8 com 9 tarefas (1.1=task_2d21a07aad0f, 2.1=task_69913cb7c41d, 3.1=task_b261158a1519, 3.2=task_1cb7baaf84b4, 3.3=task_66e4d9bb1064, 3.4=task_972483514c3f, 3.5=task_6b6a9f3cad11, 3.6=task_41e9fea981d8, 4.1=task_13b917022901).
- PR #1 (1.1, commit 87d938c, https://github.com/LucasKohler/pc-guard/pull/1): R2 limpa (0 achados); Lucas fará merge manual na dev (billing do GitHub Actions bloqueia CI). Conferir se já está MERGED para marcar [x] em 1.1 e remover daemon-pc-guard-1-1.
- Portão gate_d86be250b442 resolvido: Lucas mandou corrigir todos os 8 achados da R2 no PR #2 (commit 9d13527, https://github.com/LucasKohler/pc-guard/pull/2) com testes e revalidar antes da Onda 3.

## Preferências e correções do Lucas
- Lucas autorizou merge manual do PR #1 sem CI agora e mandou corrigir todos os 8 achados da R2 no PR #2 antes da Onda 3.

## Tentativas rejeitadas (tarefa: motivo)
- 1.1 R1: removida guarda hashFiles Cargo.toml (87d938c); 2.1 R1: 12 achados corrigidos em 9d13527; 2.1 R2: 8 achados (gate_d86be250b442 resolvido para corrigir todos).

## Pendências e dúvidas abertas
- Corrigir os 8 achados da R2 no PR #2 (worktree daemon-pc-guard-2-1, worker pi ctx_e968928cc4da em 2 lotes <=5): (1) pipe.rs:99 alto — aceitar só SID de conta individual S-1-5-21-... (rejeitar grupos como S-1-5-11); (2) thermal.rs:199 — sustain próprio para promoção Warn->Crit; (3) thermal.rs:123 — guarda 0 RPM usando temp do componente da fan; (4) thermal.rs:144 — contador 0 RPM por ID da fan (não índice); (5) client.rs:28 — tratar/drenar ou invalidar conexão após IdMismatch; (6) transport.rs:72 — retornar IpcResponse de erro estruturado em UTF-8 inválido sem fechar conexão; (7) config.rs:80 — power_plan opcional e campo device em DisplayTarget; (8) config.rs:203 — default PC_GUARD_TELEGRAM_TOKEN.
- Após corrigir e rodar cargo test no PR #2: revalidar com Codex (revisor ctx_bb391970aebc), comentar revisão no PR #2 e conferir merge na dev antes de lançar Onda 3 (3.1..3.6).

## Workers em andamento (dispatch: tarefa)
- Nenhum rodando. Worktrees abertos: daemon-pc-guard-1-1 (PR #1, aguardando merge manual do Lucas) e daemon-pc-guard-2-1 (PR #2, pronto para receber correções da R2).
