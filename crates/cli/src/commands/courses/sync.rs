//! `polito courses sync`: every remote folder with a local one, of every
//! course.

use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, bail};
use polito_students_core::config::CourseItems;
use polito_students_core::mirror::Mirror;
use polito_students_core::polito_client::PolitoClient;
use polito_students_core::polito_client::courses::CourseFileOverview;
use polito_students_core::{Environment, paths};

use super::Teaching;
use super::transfer::{Mode, Summary, Targets, Transfer};
use super::tree::{RemotePath, Tree};

struct Job<'a> {
    id: i32,
    label: String,
    tree: Tree,
    mirror: Mirror<'a>,
}

pub async fn run(
    client: &PolitoClient,
    teachings: &[Teaching],
    env: &Environment,
    account: &str,
    force: bool,
) -> Result<()> {
    let home = paths::home_dir();
    let base = super::account_dir(&env.config, account, home.as_deref())?;
    let mut summary = Summary::default();

    for code in old_courses(env, account, teachings) {
        eprintln!("skipped {code}: not among the courses of this career");
    }

    // every tree first: two courses can share a local folder, and that has
    // to be known before writing anything
    let mut jobs = Vec::new();
    let mut seen = HashSet::new();
    let mut found = false;
    for teaching in teachings {
        let items = env.config.course_items(account, &teaching.shortcode);
        let Some(id) = teaching.id else {
            continue;
        };
        if (base.is_none() && !has_folders(items)) || !seen.insert(id) {
            continue;
        }
        found = true;
        match client.courses().files(id).await {
            Ok(entries) => jobs.push(Job {
                id,
                label: format!("{}:", teaching.shortcode),
                tree: Tree::new(entries),
                mirror: Mirror {
                    base: base.as_deref(),
                    home: home.as_deref(),
                    folder: &teaching.folder,
                    items,
                },
            }),
            Err(e) => {
                let e = anyhow::Error::from(e);
                eprintln!(
                    "failed {}: cannot list the files: {e:#}",
                    teaching.shortcode
                );
                summary.failed += 1;
            }
        }
    }
    if !found {
        bail!(
            "no local folder to sync: set one with `polito courses config-dir <path>`, \
             adding `--course <course>` for a single course, or with `lcd` in \
             `polito courses files <course>` for a single folder"
        );
    }

    let mut targets = Targets::default();
    for job in &jobs {
        targets.add(&job.label, &job.tree, &job.mirror);
    }
    let state_file = env.paths.sync_file();
    for job in &jobs {
        let selected = select(&job.tree, &job.mirror);
        for path in selected.gone {
            eprintln!("skipped {}{path}: no longer on the portal", job.label);
        }
        for path in selected.unresolved {
            eprintln!(
                "failed {}{path}: its local folder is relative, but the parent has none",
                job.label
            );
            summary.failed += 1;
        }
        let transfer = Transfer {
            client,
            course_id: job.id,
            label: &job.label,
            state_file: &state_file,
            targets: &targets,
        };
        let mode = Mode::Sync { force };
        transfer
            .run(&job.mirror, selected.files, mode, &mut summary)
            .await?;
    }
    summary.finish()
}

fn has_folders(items: Option<&CourseItems>) -> bool {
    items.is_some_and(|items| items.values().any(|item| item.local.is_some()))
}

/// Codes with local folders that are not courses of the career any more.
fn old_courses<'a>(env: &'a Environment, account: &str, teachings: &[Teaching]) -> Vec<&'a str> {
    let Some(account) = env.config.accounts.get(account) else {
        return Vec::new();
    };
    account
        .courses
        .iter()
        .filter(|(code, items)| {
            has_folders(Some(items)) && !teachings.iter().any(|t| t.shortcode == **code)
        })
        .map(|(code, _)| code.as_str())
        .collect()
}

struct Selected<'a> {
    /// Files with at least one local path.
    files: BTreeMap<&'a RemotePath, &'a CourseFileOverview>,
    /// Mapped folders the portal does not have.
    gone: Vec<RemotePath>,
    /// Mapped folders whose relative local folder starts from nowhere.
    unresolved: Vec<RemotePath>,
}

fn select<'a>(tree: &'a Tree, mirror: &Mirror<'_>) -> Selected<'a> {
    let files = tree
        .all_files()
        .filter(|(path, _)| !mirror.locations(path.segments(), false).is_empty())
        .collect();
    let mut gone = Vec::new();
    let mut unresolved = Vec::new();
    for (key, item) in mirror.items.into_iter().flatten() {
        if item.local.is_none() {
            continue;
        }
        let path = RemotePath::root().resolve(key);
        match tree.lookup(&path) {
            None => gone.push(path),
            Some(node) if node.is_dir() => {
                if mirror.locations(path.segments(), true).is_empty() {
                    unresolved.push(path);
                }
            }
            Some(_) => {}
        }
    }
    Selected {
        files,
        gone,
        unresolved,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use polito_students_core::config::ItemConfig;

    use super::super::tree::tests::sample;
    use super::*;

    fn mapped(entries: &[(&str, &str)]) -> CourseItems {
        entries
            .iter()
            .map(|(remote, local)| {
                let item = ItemConfig {
                    local: Some(PathBuf::from(local)),
                    name: None,
                };
                ((*remote).to_owned(), item)
            })
            .collect()
    }

    fn selected(base: Option<&str>, items: &CourseItems) -> [Vec<String>; 3] {
        let tree = sample();
        let mirror = Mirror {
            base: base.map(Path::new),
            home: None,
            folder: &["Web".to_owned()],
            items: Some(items),
        };
        let selected = select(&tree, &mirror);
        let text = |paths: Vec<RemotePath>| paths.iter().map(ToString::to_string).collect();
        [
            selected.files.keys().map(ToString::to_string).collect(),
            text(selected.gone),
            text(selected.unresolved),
        ]
    }

    #[test]
    fn only_mapped_folders_without_account_folder() {
        let items = mapped(&[("/labs", "/uni/labs"), ("/slides/extra", "/uni/extra")]);
        let [files, gone, unresolved] = selected(None, &items);
        assert_eq!(
            files,
            [
                "/labs/lab1 solution.zip",
                "/labs/lab1.pdf",
                "/slides/extra/code.zip",
                "/slides/extra/notes.pdf",
            ]
        );
        assert!(gone.is_empty() && unresolved.is_empty());
    }

    #[test]
    fn everything_with_account_folder() {
        let [files, _, _] = selected(Some("/base"), &CourseItems::new());
        assert_eq!(files.len(), 8);
    }

    #[test]
    fn unusable_folders_are_reported() {
        let items = mapped(&[("/old", "/uni/old"), ("/slides", "notes")]);
        let [files, gone, unresolved] = selected(None, &items);
        assert!(files.is_empty());
        assert_eq!(gone, ["/old"]);
        assert_eq!(unresolved, ["/slides"]);
    }

    #[test]
    fn a_name_alone_is_not_a_folder_to_sync() {
        let mut items = CourseItems::new();
        items.entry("/slides".to_owned()).or_default().name = Some("lucidi".to_owned());
        assert!(!has_folders(Some(&items)));
        assert!(!has_folders(None));
        assert!(has_folders(Some(&mapped(&[("/", "/uni")]))));
    }
}
