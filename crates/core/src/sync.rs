//! What has been downloaded, to tell apart files changed on the portal from
//! files changed by the user. Kept in `sync.json` in the data folder.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Size and modification time of a file as written by a download.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    modified_ns: u64,
}

impl Stamp {
    /// `None` when there is no file.
    fn of(path: &Path) -> Result<Option<Self>> {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let modified = metadata
            .modified()
            .with_context(|| format!("cannot read {}", path.display()))?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(Some(Self {
            size: metadata.len(),
            modified_ns: u64::try_from(modified.as_nanos()).unwrap_or(u64::MAX),
        }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    /// Version of the remote file that was downloaded.
    remote: String,
    local: Stamp,
}

/// A local file compared with the remote one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Missing,
    Current,
    /// Changed on the portal, untouched locally.
    Outdated,
    /// Changed by the user after the download.
    Modified {
        remote_changed: bool,
    },
    /// There, but not downloaded by us.
    Untracked,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncState {
    files: BTreeMap<String, Record>,
}

impl SyncState {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("invalid {}: delete it to start over", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        }
        let text = serde_json::to_string(self).context("cannot encode the download records")?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text).with_context(|| format!("cannot write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
    }

    /// `remote` identifies the current version of the remote file.
    pub fn status(&self, local: &Path, remote: &str) -> Result<Status> {
        let Some(stamp) = Stamp::of(local)? else {
            return Ok(Status::Missing);
        };
        Ok(match self.files.get(&key(local)) {
            None => Status::Untracked,
            Some(record) if record.local != stamp => Status::Modified {
                remote_changed: record.remote != remote,
            },
            Some(record) if record.remote == remote => Status::Current,
            Some(_) => Status::Outdated,
        })
    }

    /// Remembers that `local` has just been written with version `remote`.
    pub fn record(&mut self, local: &Path, remote: &str) -> Result<()> {
        let stamp =
            Stamp::of(local)?.with_context(|| format!("{} disappeared", local.display()))?;
        let record = Record {
            remote: remote.to_owned(),
            local: stamp,
        };
        self.files.insert(key(local), record);
        Ok(())
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_follows_both_sides() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("polito-sync-test-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let file = dir.join("a.txt");
        let state_file = dir.join("sync.json");
        let mut state = SyncState::load(&state_file)?;
        assert_eq!(state.status(&file, "v1")?, Status::Missing);

        fs::write(&file, "one")?;
        assert_eq!(state.status(&file, "v1")?, Status::Untracked);

        state.record(&file, "v1")?;
        state.save(&state_file)?;
        let state = SyncState::load(&state_file)?;
        assert_eq!(state.status(&file, "v1")?, Status::Current);
        assert_eq!(state.status(&file, "v2")?, Status::Outdated);

        fs::write(&file, "edited by the user")?;
        assert_eq!(
            state.status(&file, "v1")?,
            Status::Modified {
                remote_changed: false
            }
        );
        assert_eq!(
            state.status(&file, "v2")?,
            Status::Modified {
                remote_changed: true
            }
        );

        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
