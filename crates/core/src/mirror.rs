//! Where the course material goes on the local disk.
//!
//! Nothing has a local path until the user gives one, in two ways:
//! - a folder for the whole account: a remote entry is then at
//!   `<account folder>/<course>/<remote path>`
//! - a local folder for a remote folder: its content goes there, and also
//!   where its parent puts it, if the parent has a different local folder
//!
//! Remote entries can also have a different local name.

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};

use crate::config::CourseItems;

/// The local layout of one course.
pub struct Mirror<'a> {
    /// Folder of the account, absolute, if the user has set one.
    pub base: Option<&'a Path>,
    /// Replaces a leading `~` in the configured paths.
    pub home: Option<&'a Path>,
    /// Default folders of the course below `base`: its name, then the name
    /// of the module for a module.
    pub folder: &'a [String],
    pub items: Option<&'a CourseItems>,
}

impl Mirror<'_> {
    /// Local folders of the remote folder `remote` (names from the course
    /// root), or local paths of the file when `is_dir` is false. Empty when
    /// neither the account nor a folder on the way has a local folder.
    pub fn locations(&self, remote: &[String], is_dir: bool) -> Vec<PathBuf> {
        let item = |key: &str| self.items.and_then(|items| items.get(key));

        let root = item("/");
        let mut course: Vec<String> = self.folder.iter().map(|name| safe_name(name)).collect();
        if let (Some(name), Some(last)) = (root.and_then(|r| r.name.as_ref()), course.last_mut()) {
            *last = safe_name(name);
        }
        // the folder a relative path of a child starts from
        let mut current = self.base.map(|base| {
            let mut default = base.to_path_buf();
            default.extend(course);
            default
        });
        let mut locations: Vec<PathBuf> = current.iter().cloned().collect();
        if let Some(local) = root.and_then(|r| r.local.as_deref())
            && let Some(folder) = resolve(self.base, local, self.home)
        {
            locations.push(folder.clone());
            current = Some(folder);
        }

        let mut key = String::new();
        for (i, remote_name) in remote.iter().enumerate() {
            key.push('/');
            key.push_str(remote_name);
            let entry = item(&key);
            let name = safe_name(entry.and_then(|e| e.name.as_ref()).unwrap_or(remote_name));
            for location in &mut locations {
                location.push(&name);
            }
            let parent = current;
            current = parent.as_ref().map(|parent| parent.join(&name));

            let is_folder = is_dir || i + 1 < remote.len();
            if is_folder
                && let Some(local) = entry.and_then(|e| e.local.as_deref())
                && let Some(folder) = resolve(parent.as_deref(), local, self.home)
            {
                locations.push(folder.clone());
                current = Some(folder);
            }
        }

        let mut unique: Vec<PathBuf> = Vec::with_capacity(locations.len());
        for location in locations {
            if !unique.contains(&location) {
                unique.push(location);
            }
        }
        unique
    }
}

/// `path` from `base`: `~` is the home, absolute paths ignore `base`, `.`
/// and `..` are resolved by name. `None` when it needs a folder that is not
/// known.
pub fn resolve(base: Option<&Path>, path: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let joined = if let Ok(rest) = path.strip_prefix("~") {
        home?.join(rest)
    } else if path.is_absolute() {
        path.to_path_buf()
    } else {
        base?.join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// Prevent path traversal.
pub fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' => '_',
            c => c,
        })
        .collect();
    match name.as_str() {
        "" | "." | ".." => "_".to_owned(),
        _ => name,
    }
}

pub fn check_name(name: &str) -> Result<()> {
    if safe_name(name) != name {
        bail!("{name:?} is not a valid file name");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ItemConfig;

    fn names(path: &str) -> Vec<String> {
        path.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn items(entries: &[(&str, Option<&str>, Option<&str>)]) -> CourseItems {
        entries
            .iter()
            .map(|(key, local, name)| {
                let item = ItemConfig {
                    local: local.map(PathBuf::from),
                    name: name.map(str::to_owned),
                };
                ((*key).to_owned(), item)
            })
            .collect()
    }

    fn locations(items: &CourseItems, remote: &str, is_dir: bool) -> Vec<String> {
        locations_in(Some("/base"), items, remote, is_dir)
    }

    fn locations_in(
        base: Option<&str>,
        items: &CourseItems,
        remote: &str,
        is_dir: bool,
    ) -> Vec<String> {
        let mirror = Mirror {
            base: base.map(Path::new),
            home: Some(Path::new("/home/me")),
            folder: &["Web".to_owned()],
            items: Some(items),
        };
        mirror
            .locations(&names(remote), is_dir)
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    }

    #[test]
    fn default_layout_follows_the_remote_one() {
        let none = items(&[]);
        assert_eq!(locations(&none, "/", true), ["/base/Web"]);
        assert_eq!(
            locations(&none, "slides/a.pdf", false),
            ["/base/Web/slides/a.pdf"]
        );
    }

    #[test]
    fn without_account_folder_only_mapped_folders_have_a_path() {
        let set = items(&[("/slides", Some("/uni/slides"), None)]);
        let paths = |remote, is_dir| locations_in(None, &set, remote, is_dir);
        assert!(paths("/", true).is_empty());
        assert!(paths("labs/a.pdf", false).is_empty());
        assert_eq!(paths("slides", true), ["/uni/slides"]);
        assert_eq!(paths("slides/x/a.pdf", false), ["/uni/slides/x/a.pdf"]);
    }

    #[test]
    fn relative_paths_need_a_parent_with_a_local_folder() {
        let set = items(&[
            ("/slides", Some("notes"), None),
            ("/labs", Some("~/labs"), None),
            ("/labs/one", Some("../first"), None),
        ]);
        let paths = |remote| locations_in(None, &set, remote, true);
        assert!(paths("slides").is_empty());
        assert_eq!(paths("labs/one"), ["/home/me/labs/one", "/home/me/first"]);
    }

    #[test]
    fn a_folder_adds_a_location_to_its_content() {
        let set = items(&[("/slides", Some("/uni/slides"), None)]);
        assert_eq!(
            locations(&set, "slides/x/a.pdf", false),
            ["/base/Web/slides/x/a.pdf", "/uni/slides/x/a.pdf"]
        );
        assert_eq!(
            locations(&set, "labs/a.pdf", false),
            ["/base/Web/labs/a.pdf"]
        );
    }

    #[test]
    fn parent_and_child_folders_all_get_a_copy() {
        let set = items(&[
            ("/slides", Some("/uni"), None),
            ("/slides/extra", Some("~/extra"), None),
        ]);
        assert_eq!(
            locations(&set, "slides/extra/a.pdf", false),
            [
                "/base/Web/slides/extra/a.pdf",
                "/uni/extra/a.pdf",
                "/home/me/extra/a.pdf",
            ]
        );
    }

    #[test]
    fn relative_paths_start_from_the_folder_of_the_parent() {
        let set = items(&[
            ("/", Some("mine"), None),
            ("/slides", Some("../notes"), None),
            ("/slides/extra", Some("more"), None),
        ]);
        // the course, relative to the account
        assert_eq!(locations(&set, "/", true), ["/base/Web", "/base/mine"]);
        assert_eq!(
            locations(&set, "slides/extra", true),
            [
                "/base/Web/slides/extra",
                "/base/mine/slides/extra",
                "/base/notes/extra",
                "/base/notes/more",
            ]
        );
    }

    #[test]
    fn same_folder_as_the_parent_gives_one_copy() {
        let set = items(&[("/slides", Some("slides"), None)]);
        assert_eq!(
            locations(&set, "slides/a.pdf", false),
            ["/base/Web/slides/a.pdf"]
        );
    }

    #[test]
    fn names_replace_remote_names_everywhere() {
        let set = items(&[
            ("/", None, Some("web1")),
            ("/slides", Some("/uni"), Some("lucidi")),
            ("/slides/a.pdf", None, Some("first.pdf")),
        ]);
        assert_eq!(
            locations(&set, "slides/a.pdf", false),
            ["/base/web1/lucidi/first.pdf", "/uni/first.pdf"]
        );
    }

    #[test]
    fn a_local_folder_on_a_file_is_ignored() {
        let set = items(&[("/a.pdf", Some("/uni"), None)]);
        assert_eq!(locations(&set, "a.pdf", false), ["/base/Web/a.pdf"]);
    }

    #[test]
    fn hostile_names_stay_inside() {
        let set = items(&[("/x", None, Some("../../etc"))]);
        assert_eq!(locations(&set, "x", false), ["/base/Web/.._.._etc"]);
        assert_eq!(safe_name(".."), "_");
        assert_eq!(safe_name(""), "_");
        assert!(check_name("a/b").is_err());
        assert!(check_name("lab 1.pdf").is_ok());
    }

    #[test]
    fn resolve_paths() {
        let home = Some(Path::new("/home/me"));
        let base = Some(Path::new("/base"));
        let resolved = |base, path: &str| resolve(base, Path::new(path), home);
        assert_eq!(resolved(base, "../a/./b"), Some(PathBuf::from("/a/b")));
        assert_eq!(resolved(None, "/a"), Some(PathBuf::from("/a")));
        assert_eq!(resolved(None, "~/a"), Some(PathBuf::from("/home/me/a")));
        assert_eq!(resolved(None, "a"), None);
        assert_eq!(resolve(base, Path::new("~/a"), None), None);
    }
}
