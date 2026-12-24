mod auth;
mod config;
mod courses;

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
    /// Courses of the current career and their material
    #[command(subcommand)]
    Courses(courses::CoursesCommand),
}

pub async fn run(command: Command, mut env: Environment) -> Result<()> {
    match command {
        Command::Auth(cmd) => auth::run(cmd, &env).await,
        Command::Config(cmd) => config::run(cmd, &env),
        Command::Courses(cmd) => courses::run(cmd, &mut env).await,
    }
}
