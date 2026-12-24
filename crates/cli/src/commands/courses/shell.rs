//! `polito courses files`: an sftp-like shell on the material of a course.
//!
//! The material is fetched once when the shell starts; `cd`, `ls` and
//! `find` work on that copy, `download` and `sync` fetch the file contents.
//! Where files go is configured with `lcd` and `lname`, see
//! [`polito_students_core::mirror`].

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use polito_students_core::Environment;
use polito_students_core::config::CourseItems;
use polito_students_core::mirror::{self, Mirror};
use polito_students_core::paths;
use polito_students_core::polito_client::PolitoClient;
use rustyline::config::Config;
use rustyline::error::ReadlineError;
use rustyline::history::DefaultHistory;
use rustyline::{CompletionType, Editor};

use super::Course;
use super::complete::ShellHelper;
use super::transfer::{Mode, Summary, Targets, Transfer};
use super::tree::{Match, Node, RemotePath, Tree, entry_name};
use crate::table::{EMPTY, Table};

#[derive(Debug, Parser)]
#[command(multicall = true)]
struct Line {
    #[command(subcommand)]
    command: ShellCommand,
}

#[derive(Debug, Subcommand)]
enum ShellCommand {
    /// Change the remote directory (the root when no path is given)
    ///
    /// The path can be a glob (`cd sl*/ex*`): it must match exactly one
    /// directory.
    Cd { path: Option<String> },
    /// List the remote directory, or the entries matching the patterns
    Ls {
        /// Long format: type, size, creation date and name
        #[arg(short = 'l')]
        long: bool,
        patterns: Vec<String>,
    },
    /// Print the remote directory
    Pwd,
    /// Search below the remote directory, recursively
    ///
    /// A pattern without `/` is matched against the names at any depth
    /// (`find '*.pdf'`); with `/` it is a path glob, as for `ls`.
    Find {
        #[arg(default_value = "*")]
        pattern: String,
    },
    /// Download files, and directories with everything inside
    ///
    /// Files go to their local paths (see `lpwd`), an error when they have
    /// none; those already there are skipped. Patterns: `*` and `?` within a name, `**` across
    /// directories, `[abc]`, `{a,b}`.
    #[command(visible_alias = "get")]
    Download {
        #[arg(required = true)]
        patterns: Vec<String>,
        /// Overwrite local files that already exist
        #[arg(short, long)]
        force: bool,
    },
    /// Download new files and files changed on the portal
    ///
    /// Files changed locally, or not downloaded by polito, are kept. It is
    /// an error when a file or folder has no local path (see `lpwd`).
    Sync {
        /// The current remote directory when none is given
        patterns: Vec<String>,
        /// Also overwrite files changed locally
        #[arg(short, long)]
        force: bool,
    },
    /// Give a remote folder a local folder, and save it
    ///
    /// If the parent has a local folder too, files are saved in both. A
    /// relative path starts from the local folder of the parent (for `/`,
    /// from `polito courses config-dir`); `~` is the home.
    Lcd {
        local: PathBuf,
        /// The current remote directory when not given
        remote: Option<String>,
    },
    /// Print the local folders of a remote folder, or the local paths of a file
    Lpwd {
        /// The current remote directory when not given
        remote: Option<String>,
    },
    /// Give a remote file or folder a different local name, and save it
    Lname { remote: String, name: String },
    /// Forget the local folder and name of a remote file or folder
    Lunset { remote: String },
    /// Clear the screen
    Clear,
    /// Leave the shell
    #[command(visible_alias = "quit")]
    Exit,
}

pub(super) const COMMANDS: &[&str] = &[
    "cd", "ls", "pwd", "find", "download", "get", "sync", "lcd", "lpwd", "lname", "lunset",
    "clear", "exit", "quit", "help",
];

struct Shell<'a> {
    client: &'a PolitoClient,
    course: &'a Course,
    tree: Arc<Tree>,
    cwd: RemotePath,
    env: Environment,
    /// Username the local settings belong to.
    account: String,
    /// Folder of the account, absolute, if set.
    base: Option<PathBuf>,
    home: Option<PathBuf>,
}

enum Flow {
    Continue,
    Clear,
    Exit,
}

pub async fn run(
    client: &PolitoClient,
    course: &Course,
    env: Environment,
    account: String,
) -> Result<()> {
    let entries = client
        .courses()
        .files(course.id)
        .await
        .with_context(|| format!("cannot list the files of {}", course.shortcode))?;
    let tree = Arc::new(Tree::new(entries));
    let home = paths::home_dir();
    let base = super::account_dir(&env.config, &account, home.as_deref())?;
    let mut shell = Shell {
        client,
        course,
        tree: Arc::clone(&tree),
        cwd: RemotePath::root(),
        env,
        account,
        base,
        home,
    };

    let interactive = std::io::stdin().is_terminal();
    if interactive {
        println!(
            "{} {}: type `help` for the commands, `exit` or Ctrl-D to leave",
            course.shortcode, course.name
        );
        if let Some(base) = &shell.base {
            println!("download folder: {}", base.display());
        }
    }

    let config = Config::builder()
        .completion_type(CompletionType::List)
        .auto_add_history(true)
        .build();
    let mut editor: Editor<ShellHelper, DefaultHistory> =
        Editor::with_config(config).context("cannot start the line editor")?;
    editor.set_helper(Some(ShellHelper::new(tree)));

    loop {
        if let Some(helper) = editor.helper_mut() {
            helper.cwd = shell.cwd.clone();
        }
        let prompt = format!("{}:{}> ", course.shortcode, shell.cwd);
        let (returned, line) = tokio::task::spawn_blocking(move || {
            let line = editor.readline(&prompt);
            (editor, line)
        })
        .await
        .context("line editor aborted")?;
        editor = returned;

        let line = match line {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => return Ok(()),
            Err(e) => return Err(e).context("cannot read the command"),
        };

        match shell.execute(&line).await {
            Ok(Flow::Continue) => {}
            // nothing to clear when the output goes to a file or a pipe
            Ok(Flow::Clear) if std::io::stdout().is_terminal() => {
                editor.clear_screen().context("cannot clear the screen")?;
            }
            Ok(Flow::Clear) => {}
            Ok(Flow::Exit) => return Ok(()),
            // a script stops at the first error, a person can try again
            Err(e) if interactive => eprintln!("error: {e:#}"),
            Err(e) => return Err(e),
        }
    }
}

impl Shell<'_> {
    async fn execute(&mut self, line: &str) -> Result<Flow> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Ok(Flow::Continue);
        }
        let words = shlex::split(line).context("unbalanced quotes")?;
        let command = match Line::try_parse_from(words) {
            Ok(parsed) => parsed.command,
            Err(e) => {
                let usage = e.use_stderr();
                // help is not an error; clap formats both
                e.print().context("cannot write the help")?;
                if usage {
                    bail!("invalid command");
                }
                return Ok(Flow::Continue);
            }
        };

        match command {
            ShellCommand::Cd { path } => self.cd(path.as_deref())?,
            ShellCommand::Ls { long, patterns } => self.ls(long, &patterns)?,
            ShellCommand::Pwd => println!("{}", self.cwd),
            ShellCommand::Find { pattern } => self.find(&pattern)?,
            ShellCommand::Download { patterns, force } => {
                self.transfer(&patterns, Mode::Download { force }).await?;
            }
            ShellCommand::Sync { patterns, force } => {
                self.transfer(&patterns, Mode::Sync { force }).await?;
            }
            ShellCommand::Lcd { local, remote } => self.lcd(local, remote.as_deref())?,
            ShellCommand::Lpwd { remote } => self.lpwd(remote.as_deref())?,
            ShellCommand::Lname { remote, name } => self.lname(&remote, name)?,
            ShellCommand::Lunset { remote } => self.lunset(&remote)?,
            ShellCommand::Clear => return Ok(Flow::Clear),
            ShellCommand::Exit => return Ok(Flow::Exit),
        }
        Ok(Flow::Continue)
    }

    fn cd(&mut self, path: Option<&str>) -> Result<()> {
        self.cwd = match path {
            None => RemotePath::root(),
            Some(path) => self.tree.find_dir(&self.cwd, path)?.clone(),
        };
        Ok(())
    }

    fn ls(&self, long: bool, patterns: &[String]) -> Result<()> {
        let tree = &self.tree;
        let matches = if patterns.is_empty() {
            tree.find(&self.cwd, ".")?
        } else {
            self.matches(tree, patterns)?
        };

        // as in the shell: files first, then the content of each directory
        let (dirs, files): (Vec<Match<'_>>, Vec<Match<'_>>) =
            matches.into_iter().partition(|m| m.node.is_dir());
        let listed: Vec<(String, Node<'_>)> = files
            .iter()
            .map(|m| (self.display_path(m.path), m.node))
            .collect();
        let mut sections = Vec::new();
        if !listed.is_empty() {
            sections.push((None, listed));
        }
        let headers = dirs.len() + sections.len() > 1;
        for dir in &dirs {
            let Node::Dir(entries) = dir.node else {
                continue;
            };
            let content = entries
                .iter()
                .map(|entry| {
                    let path = dir.path.join(entry_name(entry));
                    let node = tree.lookup(&path);
                    (entry_name(entry).to_owned(), node)
                })
                .filter_map(|(name, node)| Some((name, node?)))
                .collect();
            let header = headers.then(|| self.display_path(dir.path));
            sections.push((header, content));
        }

        for (i, (header, entries)) in sections.iter().enumerate() {
            if i > 0 {
                println!();
            }
            if let Some(header) = header {
                println!("{header}:");
            }
            print_entries(long, entries)?;
        }
        Ok(())
    }

    fn find(&self, pattern: &str) -> Result<()> {
        let pattern = if pattern.contains('/') {
            pattern.to_owned()
        } else {
            format!("**/{pattern}")
        };
        for found in self.tree.find(&self.cwd, &pattern)? {
            let suffix = if found.node.is_dir() { "/" } else { "" };
            println!("{}{suffix}", self.display_path(found.path));
        }
        Ok(())
    }

    async fn transfer(&self, patterns: &[String], mode: Mode) -> Result<()> {
        let tree = &self.tree;
        let matches = if patterns.is_empty() {
            tree.find(&self.cwd, ".")?
        } else {
            self.matches(tree, patterns)?
        };
        // all or nothing: no partial copy because some folder has no path
        for found in &matches {
            self.local_paths(found)?;
        }
        let files = tree.files_of(&matches);
        if files.is_empty() {
            println!("nothing to download");
            return Ok(());
        }
        let mirror = self.mirror();
        let mut targets = Targets::default();
        targets.add("", tree, &mirror);
        let transfer = Transfer {
            client: self.client,
            course_id: self.course.id,
            label: "",
            state_file: &self.env.paths.sync_file(),
            targets: &targets,
        };
        let mut summary = Summary::default();
        transfer.run(&mirror, files, mode, &mut summary).await?;
        summary.finish()
    }

    fn mirror(&self) -> Mirror<'_> {
        Mirror {
            base: self.base.as_deref(),
            home: self.home.as_deref(),
            folder: &self.course.folder,
            items: self
                .env
                .config
                .course_items(&self.account, &self.course.shortcode),
        }
    }

    fn has_settings(&self, key: &str) -> bool {
        self.mirror()
            .items
            .is_some_and(|items| items.contains_key(key))
    }

    fn update_items(&mut self, change: impl FnOnce(&mut CourseItems)) -> Result<()> {
        let (account, course) = (&self.account, &self.course.shortcode);
        self.env
            .update_config(|config| change(config.course_items_mut(account, course)))
            .context("cannot save the configuration")
    }

    fn lcd(&mut self, local: PathBuf, remote: Option<&str>) -> Result<()> {
        if local.as_os_str().is_empty() {
            bail!("empty local path");
        }
        let found = self.tree.find_one(&self.cwd, remote.unwrap_or("."))?;
        if !found.node.is_dir() {
            bail!(
                "{}: not a directory, only folders can be mapped",
                found.path
            );
        }
        let path = found.path.clone();
        let key = path.to_string();

        // where it would end up, before saving anything
        let mut items = self.mirror().items.cloned().unwrap_or_default();
        items.entry(key.clone()).or_default().local = Some(local.clone());
        let mirror = Mirror {
            items: Some(&items),
            ..self.mirror()
        };
        let locations = mirror.locations(path.segments(), true);
        if locations.is_empty() {
            bail!(
                "{}: relative path, but the parent of {path} has no local folder: \
                 use an absolute path or `~/...`",
                local.display()
            );
        }
        for location in locations {
            if location.exists() && !location.is_dir() {
                bail!("{}: not a directory", location.display());
            }
        }

        self.update_items(|items| items.entry(key).or_default().local = Some(local))?;
        self.print_locations(&path, true);
        Ok(())
    }

    fn lpwd(&self, remote: Option<&str>) -> Result<()> {
        let found = self.tree.find_one(&self.cwd, remote.unwrap_or("."))?;
        for location in self.local_paths(&found)? {
            println!("{}", location.display());
        }
        Ok(())
    }

    /// At least one, or an error saying how to set it.
    fn local_paths(&self, found: &Match<'_>) -> Result<Vec<PathBuf>> {
        let is_dir = found.node.is_dir();
        let locations = self.mirror().locations(found.path.segments(), is_dir);
        if locations.is_empty() {
            let folder = if is_dir {
                found.path.clone()
            } else {
                found.path.resolve("..")
            };
            bail!(
                "{}: no local path, set one with `lcd <local> '{folder}'`, or for all \
                 the courses with `polito courses config-dir <path>`",
                found.path
            );
        }
        Ok(locations)
    }

    fn print_locations(&self, path: &RemotePath, is_dir: bool) {
        for location in self.mirror().locations(path.segments(), is_dir) {
            println!("{}", location.display());
        }
    }

    fn lname(&mut self, remote: &str, name: String) -> Result<()> {
        mirror::check_name(&name)?;
        let found = self.tree.find_one(&self.cwd, remote)?;
        let (path, is_dir) = (found.path.clone(), found.node.is_dir());
        let key = path.to_string();
        self.update_items(|items| items.entry(key).or_default().name = Some(name))?;
        self.print_locations(&path, is_dir);
        Ok(())
    }

    fn lunset(&mut self, remote: &str) -> Result<()> {
        // the entry may be gone from the portal: try the path as written first
        let literal = self.cwd.resolve(remote).to_string();
        let key = if self.has_settings(&literal) {
            literal
        } else {
            self.tree.find_one(&self.cwd, remote)?.path.to_string()
        };
        if !self.has_settings(&key) {
            bail!("nothing set for {key}");
        }
        self.update_items(|items| {
            items.remove(&key);
        })
    }

    /// Every pattern must match something.
    fn matches<'t>(&self, tree: &'t Tree, patterns: &[String]) -> Result<Vec<Match<'t>>> {
        let mut all = Vec::new();
        for pattern in patterns {
            let found = tree.find(&self.cwd, pattern)?;
            if found.is_empty() {
                bail!("{pattern}: no such file or directory");
            }
            all.extend(found);
        }
        Ok(all)
    }

    /// Relative to the remote directory when inside it, absolute otherwise.
    fn display_path(&self, path: &RemotePath) -> String {
        match path.strip_prefix(&self.cwd) {
            Some([]) => ".".to_owned(),
            Some(rest) => rest.join("/"),
            None => path.to_string(),
        }
    }
}

fn print_entries(long: bool, entries: &[(String, Node<'_>)]) -> Result<()> {
    if !long {
        for (name, node) in entries {
            let suffix = if node.is_dir() { "/" } else { "" };
            println!("{name}{suffix}");
        }
        return Ok(());
    }
    let mut table = Table::new(&["TYPE", "KB", "CREATED", "NAME"]);
    for (name, node) in entries {
        match node {
            Node::Dir(_) => table.row(["dir", EMPTY, EMPTY, name.as_str()]),
            Node::File(file) => table.row([
                "file".to_owned(),
                file.size_in_kilo_bytes.to_string(),
                file.created_at.format("%Y-%m-%d").to_string(),
                name.clone(),
            ]),
        }
    }
    table.print()
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use polito_students_core::client;

    use super::super::tree::tests::sample;
    use super::*;

    fn web() -> Course {
        Course {
            id: 1,
            shortcode: "01UDFYG".to_owned(),
            name: "Web".to_owned(),
            folder: vec!["Web".to_owned()],
        }
    }

    fn shell<'a>(
        client: &'a PolitoClient,
        course: &'a Course,
        config: polito_students_core::config::Config,
    ) -> Result<Shell<'a>> {
        Ok(Shell {
            client,
            course,
            tree: Arc::new(sample()),
            cwd: RemotePath::root(),
            env: Environment {
                paths: paths::Paths::discover()?,
                config,
            },
            account: "s123456".to_owned(),
            base: None,
            home: None,
        })
    }

    // fails before any request
    #[tokio::test]
    async fn transfers_fail_without_a_local_path() -> Result<()> {
        let mut config = polito_students_core::config::Config::default();
        config
            .course_items_mut("s123456", "01UDFYG")
            .entry("/slides".to_owned())
            .or_default()
            .local = Some(PathBuf::from("/uni/slides"));
        let client = client::build_unauthenticated(&config)?;
        let course = web();
        let shell = shell(&client, &course, config)?;

        for mode in [Mode::Download { force: true }, Mode::Sync { force: true }] {
            for pattern in ["labs", "labs/lab1.pdf", "/", "*"] {
                let result = shell.transfer(&[pattern.to_owned()], mode).await;
                let error = result.err().map(|e| e.to_string()).unwrap_or_default();
                assert!(error.contains("no local path"), "{pattern}: {error}");
            }
        }
        let error = shell.lpwd(Some("labs/lab1.pdf")).err();
        assert!(error.is_some_and(|e| e.to_string().contains("lcd <local> '/labs'")));

        let found = shell.tree.find_one(&shell.cwd, "slides/intro.pdf")?;
        assert_eq!(
            shell.local_paths(&found)?,
            [PathBuf::from("/uni/slides/intro.pdf")]
        );
        Ok(())
    }

    #[test]
    fn shell_definition_is_valid() {
        Line::command().debug_assert();
    }

    #[test]
    fn completion_knows_every_command() {
        let command = Line::command();
        for sub in command.get_subcommands() {
            assert!(COMMANDS.contains(&sub.get_name()), "{}", sub.get_name());
            for alias in sub.get_visible_aliases() {
                assert!(COMMANDS.contains(&alias), "{alias}");
            }
        }
    }

    #[test]
    fn help_is_not_a_usage_error() {
        for words in [vec!["help"], vec!["help", "download"], vec!["ls", "--help"]] {
            let result = Line::try_parse_from(words);
            assert!(result.is_err_and(|e| !e.use_stderr()));
        }
        assert!(Line::try_parse_from(["nope"]).is_err_and(|e| e.use_stderr()));
    }

    #[test]
    fn parses_quoted_names_and_aliases() -> Result<()> {
        let words =
            shlex::split("get -f 'lab1 solution.zip' slides/*.pdf").context("split failed")?;
        let parsed = Line::try_parse_from(words)?;
        let ShellCommand::Download { patterns, force } = parsed.command else {
            bail!("not a download");
        };
        assert!(force);
        assert_eq!(patterns, ["lab1 solution.zip", "slides/*.pdf"]);
        Ok(())
    }
}
