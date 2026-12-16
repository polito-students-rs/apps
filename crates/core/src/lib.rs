//! Shared core of the polito-students interfaces (CLI and TUI).
//!
//! Every executable shares the same configuration: XDG folders,
//! `config.toml` and secrets in the system keyring.

pub mod client;
pub mod config;
pub mod paths;
pub mod secrets;
pub mod session;

pub use polito_client;

use anyhow::Result;

use crate::config::Config;
use crate::paths::Paths;

/// Environment of a running interface: where things live and how the app is
/// configured.
#[derive(Debug, Clone)]
pub struct Environment {
    pub paths: Paths,
    pub config: Config,
}

impl Environment {
    /// Discovers the XDG folders and loads `config.toml` (defaults if missing).
    pub fn load() -> Result<Self> {
        let paths = Paths::discover()?;
        let config = Config::load(&paths.config_file())?;
        Ok(Self { paths, config })
    }

    pub fn save_config(&self) -> Result<()> {
        self.config.save(&self.paths.config_file())
    }
}
