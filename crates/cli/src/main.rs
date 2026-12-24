mod commands;
mod table;

use std::process::ExitCode;

use clap::Parser;
use polito_students_core::Environment;

use crate::commands::Command;

#[derive(Debug, Parser)]
#[command(
    name = "polito",
    version,
    about = "Automate your PoliTo student account"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let env = Environment::load()?;
    commands::run(cli.command, env).await
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
