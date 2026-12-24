//! Shared core of the polito-students interfaces (CLI and TUI).
//!
//! Every executable shares the same configuration: XDG folders,
//! `config.toml` and secrets in the system keyring.

pub mod client;
pub mod config;
pub mod mirror;
pub mod paths;
pub mod secrets;
pub mod session;
pub mod sync;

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

    /// Applies `change` to the configuration on disk and saves it, so edits
    /// made meanwhile by hand or by another interface are kept.
    pub fn update_config(&mut self, change: impl FnOnce(&mut Config)) -> Result<()> {
        let path = self.paths.config_file();
        let mut config = Config::load(&path)?;
        change(&mut config);
        config.save(&path)?;
        self.config = config;
        Ok(())
    }
}
