use clap::Parser;
use pc_guard_cli::{run, Cli};

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("erro: {err}");
        std::process::exit(1);
    }
}
