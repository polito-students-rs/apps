//! `config.toml`, shared by every interface.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use polito_client::Language;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub api: ApiConfig,
    /// Settings of each account, by username (matricola).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, AccountConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccountConfig {
    /// Folder of the downloaded course material; relative paths start from
    /// the home folder. When unset, only remote folders with their own local
    /// folder can be downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_dir: Option<PathBuf>,
    /// Local folders and names of remote entries, by course code.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub courses: BTreeMap<String, CourseItems>,
}

/// By remote path (`/` is the course itself, then `/slides/intro.pdf`).
pub type CourseItems = BTreeMap<String, ItemConfig>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItemConfig {
    /// Local folder of a remote folder, relative to the local folder of its
    /// parent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<PathBuf>,
    /// Local name, when different from the remote one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiConfig {
    /// API server; the SDK default (production) when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_path: Option<String>,
    /// Language preference sent on login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
}

impl Config {
    /// Reads the file; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).with_context(|| format!("invalid {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Writes the file atomically (temporary file + rename), creating its folder.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .with_context(|| format!("{} has no parent folder", path.display()))?;
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;

        let text = self.to_toml()?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text).with_context(|| format!("cannot write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn course_items(&self, account: &str, course: &str) -> Option<&CourseItems> {
        self.accounts.get(account)?.courses.get(course)
    }

    pub fn course_items_mut(&mut self, account: &str, course: &str) -> &mut CourseItems {
        self.accounts
            .entry(account.to_owned())
            .or_default()
            .courses
            .entry(course.to_owned())
            .or_default()
    }

    pub fn parse(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }

    pub fn to_toml(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() -> Result<()> {
        assert_eq!(Config::parse("")?, Config::default());
        Ok(())
    }

    #[test]
    fn roundtrip() -> Result<()> {
        let config = Config {
            api: ApiConfig {
                base_path: Some("http://127.0.0.1:4010".to_owned()),
                language: Some(Language::En),
            },
            ..Config::default()
        };
        assert_eq!(Config::parse(&config.to_toml()?)?, config);
        Ok(())
    }

    #[test]
    fn account_settings_roundtrip() -> Result<()> {
        let mut config = Config::default();
        config
            .accounts
            .entry("s123456".to_owned())
            .or_default()
            .download_dir = Some(PathBuf::from("polito"));
        config
            .course_items_mut("s123456", "01ABCDE")
            .entry("/slides".to_owned())
            .or_default()
            .local = Some(PathBuf::from("../notes"));
        let text = config.to_toml()?;
        assert!(
            text.contains(r#"[accounts.s123456.courses.01ABCDE."/slides"]"#),
            "{text}"
        );
        assert_eq!(Config::parse(&text)?, config);
        Ok(())
    }

    #[test]
    fn rejects_unknown_fields() {
        assert!(Config::parse("[api]\ntypo = 1\n").is_err());
    }

    #[test]
    fn missing_file_gives_defaults() -> Result<()> {
        let path = std::env::temp_dir().join("polito-students-missing/config.toml");
        assert_eq!(Config::load(&path)?, Config::default());
        Ok(())
    }
}
