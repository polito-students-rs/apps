use anyhow::Result;
use clap::Subcommand;
use polito_students_core::Environment;

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print the path of config.toml
    Path,
    /// Print the current configuration
    Show,
}

pub fn run(command: ConfigCommand, env: &Environment) -> Result<()> {
    match command {
        ConfigCommand::Path => println!("{}", env.paths.config_file().display()),
        ConfigCommand::Show => print!("{}", env.config.to_toml()?),
    }
    Ok(())
}
