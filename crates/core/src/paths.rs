//! XDG folders of the app (platform equivalents on macOS and Windows).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::{BaseDirs, ProjectDirs};

const QUALIFIER: &str = "it";
const ORGANIZATION: &str = "polito-students-rs";
const APPLICATION: &str = "polito-students";
const CONFIG_FILE: &str = "config.toml";
const SYNC_FILE: &str = "sync.json";

/// The home folder of the user, if the system knows it.
pub fn home_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

#[derive(Debug, Clone)]
pub struct Paths {
    config_dir: PathBuf,
    data_dir: PathBuf,
    cache_dir: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self> {
        let dirs = ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
            .context("cannot determine the home directory")?;
        Ok(Self {
            config_dir: dirs.config_dir().to_path_buf(),
            data_dir: dirs.data_dir().to_path_buf(),
            cache_dir: dirs.cache_dir().to_path_buf(),
        })
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE)
    }

    /// What has been downloaded, see [`crate::sync`].
    pub fn sync_file(&self) -> PathBuf {
        self.data_dir.join(SYNC_FILE)
    }
}
