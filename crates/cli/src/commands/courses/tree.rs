use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Context, Result, bail};
use globset::GlobBuilder;
use polito_students_core::polito_client::courses::{CourseDirectoryEntry, CourseFileOverview};

/// Absolute path in the tree, as the names from the root.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct RemotePath(Vec<String>);

impl RemotePath {
    pub fn root() -> Self {
        Self::default()
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    pub fn join(&self, name: &str) -> Self {
        let mut segments = self.0.clone();
        segments.push(name.to_owned());
        Self(segments)
    }

    /// `input` from `self`: absolute when it starts with `/`; `.` and `..`
    /// are resolved by name, without looking at the tree.
    pub fn resolve(&self, input: &str) -> Self {
        let mut segments = if input.starts_with('/') {
            Vec::new()
        } else {
            self.0.clone()
        };
        for part in input.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    segments.pop();
                }
                name => segments.push(name.to_owned()),
            }
        }
        Self(segments)
    }

    /// The part of `self` below `base`, `None` if `self` is not inside it.
    pub fn strip_prefix(&self, base: &Self) -> Option<&[String]> {
        self.0.strip_prefix(base.0.as_slice())
    }
}

impl fmt::Display for RemotePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("/");
        }
        for segment in &self.0 {
            write!(f, "/{segment}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Node<'a> {
    Dir(&'a [CourseDirectoryEntry]),
    File(&'a CourseFileOverview),
}

impl<'a> Node<'a> {
    fn of(entry: &'a CourseDirectoryEntry) -> Self {
        match entry {
            CourseDirectoryEntry::Directory(dir) => Node::Dir(&dir.files),
            CourseDirectoryEntry::File(file) => Node::File(file),
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self, Node::Dir(_))
    }
}

pub fn entry_name(entry: &CourseDirectoryEntry) -> &str {
    match entry {
        CourseDirectoryEntry::Directory(dir) => &dir.name,
        CourseDirectoryEntry::File(file) => &file.name,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Match<'a> {
    pub path: &'a RemotePath,
    pub node: Node<'a>,
}

pub struct Tree {
    root: Vec<CourseDirectoryEntry>,
    /// The root first, then every entry in depth-first order.
    index: Vec<RemotePath>,
}

impl Tree {
    pub fn new(root: Vec<CourseDirectoryEntry>) -> Self {
        let mut index = vec![RemotePath::root()];
        collect(&root, &RemotePath::root(), &mut index);
        Self { root, index }
    }

    pub fn lookup(&self, path: &RemotePath) -> Option<Node<'_>> {
        let mut node = Node::Dir(&self.root);
        for name in path.segments() {
            let Node::Dir(entries) = node else {
                return None;
            };
            node = Node::of(entries.iter().find(|entry| entry_name(entry) == name)?);
        }
        Some(node)
    }

    /// Entries matching `pattern`, relative to `cwd`, in tree order.
    ///
    /// A pattern naming an existing entry is taken literally, so names with
    /// `*`, `?` or `[` need no escaping. Otherwise it is a glob: `*` and `?`
    /// stay within a name, `**` crosses directories, `[abc]` and `{a,b}`
    /// work as in the shell.
    pub fn find(&self, cwd: &RemotePath, pattern: &str) -> Result<Vec<Match<'_>>> {
        let path = cwd.resolve(pattern);
        if let Some(node) = self.lookup(&path)
            && let Some(path) = self.index.iter().find(|p| **p == path)
        {
            return Ok(vec![Match { path, node }]);
        }
        if !has_glob(pattern) {
            return Ok(Vec::new());
        }

        let matcher = GlobBuilder::new(&path.to_string())
            .literal_separator(true)
            .backslash_escape(true)
            .build()
            .with_context(|| format!("invalid pattern {pattern}"))?
            .compile_matcher();
        Ok(self
            .index
            .iter()
            // a glob names entries: never the root, that has no name
            .filter(|path| !path.segments().is_empty() && matcher.is_match(path.to_string()))
            .filter_map(|path| {
                Some(Match {
                    path,
                    node: self.lookup(path)?,
                })
            })
            .collect())
    }

    pub fn files_of<'a>(
        &'a self,
        matches: &[Match<'a>],
    ) -> BTreeMap<&'a RemotePath, &'a CourseFileOverview> {
        let mut files = BTreeMap::new();
        for found in matches {
            match found.node {
                Node::File(file) => {
                    files.insert(found.path, file);
                }
                Node::Dir(_) => {
                    for path in &self.index {
                        if path.strip_prefix(found.path).is_some()
                            && let Some(Node::File(file)) = self.lookup(path)
                        {
                            files.insert(path, file);
                        }
                    }
                }
            }
        }
        files
    }

    /// The one entry matching `pattern`.
    pub fn find_one(&self, cwd: &RemotePath, pattern: &str) -> Result<Match<'_>> {
        let found = self.find(cwd, pattern)?;
        match found.as_slice() {
            [one] => Ok(*one),
            [] => bail!("{pattern}: no such file or directory"),
            many => Err(ambiguous(pattern, many.iter().map(|m| m.path))),
        }
    }

    pub fn all_files(&self) -> impl Iterator<Item = (&RemotePath, &CourseFileOverview)> {
        self.index
            .iter()
            .filter_map(|path| match self.lookup(path)? {
                Node::File(file) => Some((path, file)),
                Node::Dir(_) => None,
            })
    }

    pub fn find_dir(&self, cwd: &RemotePath, pattern: &str) -> Result<&RemotePath> {
        let found = self.find(cwd, pattern)?;
        let dirs: Vec<&RemotePath> = found
            .iter()
            .filter(|m| m.node.is_dir())
            .map(|m| m.path)
            .collect();
        match dirs.as_slice() {
            [dir] => Ok(dir),
            [] if found.is_empty() => bail!("{pattern}: no such directory"),
            [] => bail!("{pattern}: not a directory"),
            many => Err(ambiguous(pattern, many.iter().copied())),
        }
    }
}

fn ambiguous<'a>(pattern: &str, matches: impl Iterator<Item = &'a RemotePath>) -> anyhow::Error {
    let list: Vec<String> = matches.map(|p| format!("  {p}")).collect();
    anyhow::anyhow!("{pattern}: ambiguous, it matches\n{}", list.join("\n"))
}

fn collect(entries: &[CourseDirectoryEntry], base: &RemotePath, index: &mut Vec<RemotePath>) {
    for entry in entries {
        let path = base.join(entry_name(entry));
        index.push(path.clone());
        if let CourseDirectoryEntry::Directory(dir) = entry {
            collect(&dir.files, &path, index);
        }
    }
}

pub fn has_glob(pattern: &str) -> bool {
    pattern.contains(['*', '?', '[', '{'])
}

#[cfg(test)]
pub(crate) mod tests {
    use polito_students_core::polito_client::courses::CourseDirectory;

    use super::*;

    pub fn file(name: &str) -> CourseDirectoryEntry {
        CourseDirectoryEntry::File(Box::new(CourseFileOverview {
            id: format!("id-{name}"),
            name: name.to_owned(),
            size_in_kilo_bytes: 1,
            ..Default::default()
        }))
    }

    pub fn dir(name: &str, files: Vec<CourseDirectoryEntry>) -> CourseDirectoryEntry {
        CourseDirectoryEntry::Directory(Box::new(CourseDirectory {
            id: format!("id-{name}"),
            name: name.to_owned(),
            files,
            ..Default::default()
        }))
    }

    pub fn sample() -> Tree {
        Tree::new(vec![
            dir(
                "slides",
                vec![
                    file("intro.pdf"),
                    file("graphs.pdf"),
                    dir("extra", vec![file("notes.pdf"), file("code.zip")]),
                ],
            ),
            dir("labs", vec![file("lab1.pdf"), file("lab1 solution.zip")]),
            file("syllabus.pdf"),
            file("weird [draft].txt"),
        ])
    }

    fn paths(matches: &[Match<'_>]) -> Vec<String> {
        matches.iter().map(|m| m.path.to_string()).collect()
    }

    #[test]
    fn resolve_relative_absolute_and_dots() {
        let cwd = RemotePath::root().resolve("slides/extra");
        assert_eq!(cwd.to_string(), "/slides/extra");
        assert_eq!(cwd.resolve("..").to_string(), "/slides");
        assert_eq!(cwd.resolve("../../labs/./").to_string(), "/labs");
        assert_eq!(cwd.resolve("/labs").to_string(), "/labs");
        assert_eq!(cwd.resolve("../../../..").to_string(), "/");
    }

    #[test]
    fn lookup_dirs_and_files() {
        let tree = sample();
        let root = RemotePath::root();
        assert!(tree.lookup(&root).is_some_and(|n| n.is_dir()));
        assert!(
            tree.lookup(&root.resolve("slides/extra"))
                .is_some_and(|n| n.is_dir())
        );
        assert!(matches!(
            tree.lookup(&root.resolve("labs/lab1.pdf")),
            Some(Node::File(_))
        ));
        assert!(tree.lookup(&root.resolve("labs/lab1.pdf/x")).is_none());
        assert!(tree.lookup(&root.resolve("missing")).is_none());
    }

    #[test]
    fn star_stays_within_a_directory() -> Result<()> {
        let tree = sample();
        let found = tree.find(&RemotePath::root(), "*.pdf")?;
        assert_eq!(paths(&found), ["/syllabus.pdf"]);
        let found = tree.find(&RemotePath::root(), "slides/*.pdf")?;
        assert_eq!(paths(&found), ["/slides/intro.pdf", "/slides/graphs.pdf"]);
        Ok(())
    }

    #[test]
    fn double_star_crosses_directories() -> Result<()> {
        let tree = sample();
        let found = tree.find(&RemotePath::root(), "**/*.pdf")?;
        assert_eq!(
            paths(&found),
            [
                "/slides/intro.pdf",
                "/slides/graphs.pdf",
                "/slides/extra/notes.pdf",
                "/labs/lab1.pdf",
                "/syllabus.pdf",
            ]
        );
        Ok(())
    }

    #[test]
    fn patterns_are_relative_to_cwd() -> Result<()> {
        let tree = sample();
        let cwd = RemotePath::root().resolve("slides");
        assert_eq!(
            paths(&tree.find(&cwd, "extra/*")?),
            ["/slides/extra/notes.pdf", "/slides/extra/code.zip"]
        );
        assert_eq!(
            paths(&tree.find(&cwd, "../labs/*.zip")?),
            ["/labs/lab1 solution.zip"]
        );
        Ok(())
    }

    #[test]
    fn existing_names_are_taken_literally() -> Result<()> {
        let tree = sample();
        let found = tree.find(&RemotePath::root(), "weird [draft].txt")?;
        assert_eq!(paths(&found), ["/weird [draft].txt"]);
        Ok(())
    }

    #[test]
    fn missing_names_match_nothing() -> Result<()> {
        let tree = sample();
        assert!(tree.find(&RemotePath::root(), "nothing.pdf")?.is_empty());
        assert!(tree.find(&RemotePath::root(), "*.doc")?.is_empty());
        Ok(())
    }

    #[test]
    fn root_matches_everything() -> Result<()> {
        let tree = sample();
        let cwd = RemotePath::root().resolve("labs");
        let found = tree.find(&cwd, "..")?;
        assert_eq!(paths(&found), ["/"]);
        assert_eq!(tree.files_of(&found).len(), 8);
        Ok(())
    }

    #[test]
    fn globs_never_match_the_root() -> Result<()> {
        let tree = sample();
        let found = tree.find(&RemotePath::root(), "*")?;
        assert_eq!(
            paths(&found),
            ["/slides", "/labs", "/syllabus.pdf", "/weird [draft].txt"]
        );
        Ok(())
    }

    #[test]
    fn invalid_glob_is_an_error() {
        let tree = sample();
        assert!(tree.find(&RemotePath::root(), "x[").is_err());
    }

    #[test]
    fn directories_expand_to_their_files_once() -> Result<()> {
        let tree = sample();
        let root = RemotePath::root();
        let mut found = tree.find(&root, "slides")?;
        found.extend(tree.find(&root, "slides/*.pdf")?);
        let files: Vec<String> = tree
            .files_of(&found)
            .keys()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            files,
            [
                "/slides/extra/code.zip",
                "/slides/extra/notes.pdf",
                "/slides/graphs.pdf",
                "/slides/intro.pdf",
            ]
        );
        Ok(())
    }

    #[test]
    fn find_dir_by_name_or_glob() -> Result<()> {
        let tree = sample();
        let root = RemotePath::root();
        assert_eq!(tree.find_dir(&root, "slides")?.to_string(), "/slides");
        assert_eq!(tree.find_dir(&root, "sl*")?.to_string(), "/slides");
        assert_eq!(
            tree.find_dir(&root, "sl*/ex*")?.to_string(),
            "/slides/extra"
        );
        assert_eq!(tree.find_dir(&root, "/")?.to_string(), "/");
        let cwd = root.resolve("slides/extra");
        assert_eq!(tree.find_dir(&cwd, "../../la?s")?.to_string(), "/labs");
        Ok(())
    }

    #[test]
    fn find_dir_ignores_files() -> Result<()> {
        let tree = sample();
        // `s*` also matches syllabus.pdf
        assert_eq!(
            tree.find_dir(&RemotePath::root(), "s*")?.to_string(),
            "/slides"
        );
        Ok(())
    }

    #[test]
    fn find_dir_errors() {
        let tree = sample();
        let root = RemotePath::root();
        let error = |pattern| match tree.find_dir(&root, pattern) {
            Ok(path) => format!("unexpected {path}"),
            Err(e) => e.to_string(),
        };
        assert_eq!(error("missing"), "missing: no such directory");
        assert_eq!(error("syllabus.pdf"), "syllabus.pdf: not a directory");
        assert_eq!(error("*.pdf"), "*.pdf: not a directory");
        assert_eq!(error("*"), "*: ambiguous, it matches\n  /slides\n  /labs");
    }
}
