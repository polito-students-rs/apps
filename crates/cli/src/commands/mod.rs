mod auth;
mod config;

use anyhow::Result;
use clap::Subcommand;
use polito_students_core::Environment;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Login, logout and inspect the session
    #[command(subcommand)]
    Auth(auth::AuthCommand),
    /// Inspect the configuration
    #[command(subcommand)]
    Config(config::ConfigCommand),
}

pub async fn run(command: Command, env: Environment) -> Result<()> {
    match command {
        Command::Auth(cmd) => auth::run(cmd, &env).await,
        Command::Config(cmd) => config::run(cmd, &env),
    }
}
