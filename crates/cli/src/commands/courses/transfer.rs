//! `download` and `sync`: copies remote files to their local paths.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use polito_students_core::mirror::Mirror;
use polito_students_core::polito_client::PolitoClient;
use polito_students_core::polito_client::courses::CourseFileOverview;
use polito_students_core::sync::{Status, SyncState};

use super::tree::{RemotePath, Tree};

#[derive(Debug, Clone, Copy)]
pub enum Mode {
    /// Fetches what is not there; `force` rewrites everything.
    Download { force: bool },
    /// Fetches what is new or changed on the portal; `force` also rewrites
    /// files changed locally or not downloaded by us.
    Sync { force: bool },
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Save,
    Update,
    /// Leave the file alone, saying why.
    Keep(&'static str),
    /// Leave the file alone silently.
    Unchanged,
}

fn decide(mode: Mode, status: Status) -> Action {
    match (mode, status) {
        (_, Status::Missing) => Action::Save,
        (Mode::Download { force: true }, _) => Action::Update,
        (Mode::Download { force: false }, _) => Action::Keep("already there (use -f to overwrite)"),
        (Mode::Sync { .. }, Status::Current) => Action::Unchanged,
        (Mode::Sync { force: true }, _) | (Mode::Sync { .. }, Status::Outdated) => Action::Update,
        (
            Mode::Sync { .. },
            Status::Modified {
                remote_changed: true,
            },
        ) => Action::Keep("modified locally and on the portal (use -f to overwrite)"),
        (Mode::Sync { .. }, Status::Modified { .. }) => Action::Keep("modified locally"),
        (Mode::Sync { .. }, Status::Untracked) => {
            Action::Keep("not downloaded by polito (use -f to overwrite)")
        }
    }
}

/// Which remote files are written to each local path, to refuse the paths
/// with more than one.
#[derive(Default)]
pub struct Targets(HashMap<PathBuf, Vec<String>>);

impl Targets {
    /// Adds the files of a course; `label` goes before their remote path.
    pub fn add(&mut self, label: &str, tree: &Tree, mirror: &Mirror<'_>) {
        for (path, _) in tree.all_files() {
            for target in mirror.locations(path.segments(), false) {
                let source = format!("{label}{path}");
                self.0.entry(target).or_default().push(source);
            }
        }
    }

    fn conflict(&self, target: &Path) -> Option<&[String]> {
        self.0
            .get(target)
            .map(Vec::as_slice)
            .filter(|sources| sources.len() > 1)
    }
}

pub struct Transfer<'a> {
    pub client: &'a PolitoClient,
    pub course_id: i32,
    /// Goes before the remote paths in the messages.
    pub label: &'a str,
    pub state_file: &'a Path,
    pub targets: &'a Targets,
}

impl Transfer<'_> {
    /// Adds to `summary`; an interruption is an error.
    pub async fn run(
        &self,
        mirror: &Mirror<'_>,
        files: BTreeMap<&RemotePath, &CourseFileOverview>,
        mode: Mode,
        summary: &mut Summary,
    ) -> Result<()> {
        let mut state = SyncState::load(self.state_file)?;

        for (path, file) in files {
            let version = version(file);
            let mut wanted = Vec::new();
            for target in mirror.locations(path.segments(), false) {
                let shown = target.display();
                if let Some(sources) = self.targets.conflict(&target) {
                    eprintln!(
                        "failed {shown}: local path of several files ({}), rename with lname",
                        sources.join(", ")
                    );
                    summary.failed += 1;
                    continue;
                }
                match state.status(&target, &version) {
                    Ok(status) => match decide(mode, status) {
                        action @ (Action::Save | Action::Update) => wanted.push((target, action)),
                        Action::Keep(why) => {
                            println!("skipped {shown}: {why}");
                            summary.skipped += 1;
                        }
                        Action::Unchanged => summary.unchanged += 1,
                    },
                    Err(e) => {
                        eprintln!("failed {shown}: {e:#}");
                        summary.failed += 1;
                    }
                }
            }
            if wanted.is_empty() {
                continue;
            }

            // one request for all the copies
            let bytes = tokio::select! {
                bytes = self.fetch(file) => bytes,
                Ok(()) = tokio::signal::ctrl_c() => {
                    println!();
                    bail!("interrupted: {summary}");
                }
            };
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(e) => {
                    eprintln!("failed {}{path}: {e:#}", self.label);
                    summary.failed += wanted.len();
                    continue;
                }
            };

            for (target, action) in wanted {
                let shown = target.display();
                if let Err(e) = write_atomically(&target, &bytes).await {
                    eprintln!("failed {shown}: {e:#}");
                    summary.failed += 1;
                    continue;
                }
                state.record(&target, &version)?;
                state.save(self.state_file)?;
                let verb = if action == Action::Save {
                    summary.saved += 1;
                    "saved"
                } else {
                    summary.updated += 1;
                    "updated"
                };
                println!("{verb} {shown} ({} KB)", file.size_in_kilo_bytes);
            }
        }

        Ok(())
    }

    async fn fetch(&self, file: &CourseFileOverview) -> Result<Vec<u8>> {
        self.client
            .courses()
            .download_file(self.course_id, &file.id)
            .await
            .context("download failed")
    }
}

/// Changes whenever the portal gets a new version of the file.
fn version(file: &CourseFileOverview) -> String {
    format!(
        "{}|{}|{}",
        file.checksum,
        file.size_in_kilo_bytes,
        file.created_at.to_rfc3339()
    )
}

/// Counts of local copies.
#[derive(Default)]
pub struct Summary {
    saved: usize,
    updated: usize,
    unchanged: usize,
    skipped: usize,
    pub failed: usize,
}

impl Summary {
    /// Prints the counts; an error if anything failed.
    pub fn finish(&self) -> Result<()> {
        if self.failed > 0 {
            bail!("{self}");
        }
        println!("{self}");
        Ok(())
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} saved, {} updated, {} unchanged, {} skipped, {} failed",
            self.saved, self.updated, self.unchanged, self.skipped, self.failed
        )
    }
}

/// Temporary file next to the target, then rename: an interrupted
/// download never leaves a truncated file under the real name.
async fn write_atomically(target: &Path, bytes: &[u8]) -> Result<()> {
    let dir = target
        .parent()
        .with_context(|| format!("{} has no parent folder", target.display()))?;
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("cannot create {}", dir.display()))?;
    let name = target
        .file_name()
        .with_context(|| format!("{} has no file name", target.display()))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".part");
    let tmp = dir.join(tmp_name);

    tokio::fs::write(&tmp, bytes)
        .await
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    if let Err(e) = tokio::fs::rename(&tmp, target).await {
        let _removed = tokio::fs::remove_file(&tmp).await;
        return Err(e).with_context(|| format!("cannot write {}", target.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use polito_students_core::config::{CourseItems, ItemConfig};

    use super::super::tree::tests::sample;
    use super::*;

    const MODIFIED: Status = Status::Modified {
        remote_changed: false,
    };

    #[test]
    fn download_only_fills_gaps_unless_forced() {
        let plain = Mode::Download { force: false };
        assert_eq!(decide(plain, Status::Missing), Action::Save);
        for status in [
            Status::Current,
            Status::Outdated,
            MODIFIED,
            Status::Untracked,
        ] {
            assert!(matches!(decide(plain, status), Action::Keep(_)));
            assert_eq!(
                decide(Mode::Download { force: true }, status),
                Action::Update
            );
        }
    }

    #[test]
    fn sync_updates_without_touching_user_changes() {
        let plain = Mode::Sync { force: false };
        assert_eq!(decide(plain, Status::Missing), Action::Save);
        assert_eq!(decide(plain, Status::Outdated), Action::Update);
        assert_eq!(decide(plain, Status::Current), Action::Unchanged);
        assert!(matches!(decide(plain, MODIFIED), Action::Keep(_)));
        assert!(matches!(decide(plain, Status::Untracked), Action::Keep(_)));
    }

    #[test]
    fn forced_sync_rewrites_user_changes_but_not_current_files() {
        let forced = Mode::Sync { force: true };
        assert_eq!(decide(forced, MODIFIED), Action::Update);
        assert_eq!(decide(forced, Status::Untracked), Action::Update);
        assert_eq!(decide(forced, Status::Current), Action::Unchanged);
    }

    #[test]
    fn files_sharing_a_local_path_are_reported() {
        let tree = sample();
        let folder = ["Web".to_owned()];
        let items: CourseItems = [(
            "/slides/intro.pdf".to_owned(),
            ItemConfig {
                local: None,
                name: Some("graphs.pdf".to_owned()),
            },
        )]
        .into();
        let mirror = Mirror {
            base: Some(Path::new("/base")),
            home: None,
            folder: &folder,
            items: Some(&items),
        };
        let mut targets = Targets::default();
        targets.add("", &tree, &mirror);
        assert_eq!(
            targets.conflict(Path::new("/base/Web/slides/graphs.pdf")),
            Some(
                [
                    "/slides/intro.pdf".to_owned(),
                    "/slides/graphs.pdf".to_owned()
                ]
                .as_slice()
            )
        );
        assert_eq!(targets.conflict(Path::new("/base/Web/syllabus.pdf")), None);

        // another course saved in the same folder
        targets.add("02ABCDE:", &tree, &mirror);
        assert_eq!(
            targets.conflict(Path::new("/base/Web/syllabus.pdf")),
            Some(
                [
                    "/syllabus.pdf".to_owned(),
                    "02ABCDE:/syllabus.pdf".to_owned()
                ]
                .as_slice()
            )
        );
    }

    #[tokio::test]
    async fn atomic_write_creates_folders_and_leaves_no_temp_file() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("polito-cli-test-{}", std::process::id()));
        let target = dir.join("a/b/file.txt");
        write_atomically(&target, b"content").await?;
        assert_eq!(tokio::fs::read(&target).await?, b"content");
        assert!(!dir.join("a/b/.file.txt.part").exists());
        tokio::fs::remove_dir_all(&dir).await?;
        Ok(())
    }
}
