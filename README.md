# pc-guard

Daemon de controle, saúde e perfis de setup do KOHLER-PC.

- Detecta quedas de energia e reinícios inesperados (Event Log 41/6008) e avisa no Telegram.
- Monitora temperatura de CPU/GPU e RPM das ventoinhas (NVML + LibreHardwareMonitor).
- Aplica perfis de setup (trabalho, dev-pessoal, jogo, parsec): monitores/Hz, energia e apps.

Escrito em Rust, local e reversível. Proposta em elaboração via OpenSpec.
